#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::now_millis;
use af_desk_server::agent_instructions::READONLY_STAGED_SKILLS_DIR_NAME;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::event_hub::{Batch4State, sync_db_events_and_notify};
use af_desk_server::model_discovery::{
    ModelDiscoveryCache, ProvidersUpdatedEvent, parse_agy_models_output,
};
use af_desk_server::routes_batch3::Batch3State;
use af_desk_server::schedule::{RoutineSchedulerState, run_scheduler_tick_sync};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{
    SpawnTurnParams, extract_cli_error, resolve_workflow_step_invocation, spawn_session_turn,
};
use futures_util::{SinkExt, StreamExt};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "user-regression-test-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

type WsClient = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-user-reg-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod 0755");
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_req_with_token(port, method, path, body, TEST_TOKEN).await
}

async fn http_req_with_token(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
    token: &str,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect tcp");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json")
        .header("authorization", format!("Bearer {token}"))
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect response body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_in_process_server(root: &Path, fake_cli: Option<PathBuf>) -> RunningServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    let discovery_bin = root.join("discovery-bin");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    fs::create_dir_all(&discovery_bin).expect("discovery bin dir");

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-regression".to_string(),
        instance_id: "user-regression-suite".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(cfg, home_dir, discovery_bin, true)
        .await
        .expect("spawn server");
    srv.set_test_provider_bin(fake_cli);
    srv
}

#[tokio::test]
async fn workflow_progress_kill_switch_matches_factory_settings() {
    let root = unique_temp_dir("factory-kill-switch");
    let server = spawn_in_process_server(&root, None).await;
    let port = server.port();
    let (status, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let mut revision = 0;
    for enabled in [true, false] {
        let (status, changed) = http_req(
            port,
            Method::POST,
            "/api/factory/kill-switch",
            Some(if enabled {
                json!({ "active": true })
            } else {
                json!({ "active": false, "expectedRevision": revision })
            }),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        revision += 1;
        assert_eq!(changed["revision"], revision);
        let (status, settings) = http_req(port, Method::GET, "/api/settings", None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(changed["killSwitch"], enabled);
        assert_eq!(settings["factory"]["killSwitch"], enabled);
        assert_eq!(settings["factory"]["killSwitchRevision"], revision);
        assert_eq!(settings["factory"]["enabled"], true);
        let settings_file = root.join("data/settings.json");
        let before = fs::read(&settings_file).expect("persisted factory settings");
        for bad in [
            None,
            Some(json!({})),
            Some(json!({"active": "false"})),
            Some(json!({"active": 0})),
            Some(json!({"active": null})),
            Some(json!({"active": true, "mode": "drain"})),
        ] {
            let (status, _) = http_req(port, Method::POST, "/api/factory/kill-switch", bad).await;
            assert_eq!(status, StatusCode::BAD_REQUEST);
            assert_eq!(fs::read(&settings_file).unwrap(), before);
            let (status, settings) = http_req(port, Method::GET, "/api/settings", None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(settings["factory"]["killSwitch"], enabled);
            let (status, snapshot) = http_req(port, Method::GET, "/api/snapshot", None).await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(snapshot["settings"]["factory"]["killSwitch"], enabled);
        }
    }
    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

#[tokio::test]
async fn global_factory_reordered_resume_and_stale_settings_cannot_undo_stop() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    const SWITCH: &str = "/api/factory/kill-switch";
    let root = unique_temp_dir("factory-delayed-resume");
    let server = spawn_in_process_server(&root, None).await;
    let port = server.port();
    let (status, stale_settings) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "theme": "light", "factory": { "enabled": true, "lessonsAutoInject": true }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(stale_settings["factory"]["killSwitch"], false);
    let (status, first) =
        http_req(port, Method::POST, SWITCH, Some(json!({ "active": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        first,
        json!({ "ok": true, "killSwitch": true, "revision": 1 })
    );

    let mut old_connection = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let resume = json!({ "active": false, "expectedRevision": first["revision"] }).to_string();
    let headers = format!(
        "POST {SWITCH} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {TEST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        resume.len()
    );
    old_connection.write_all(headers.as_bytes()).await.unwrap();
    let (prefix, last_byte) = resume.as_bytes().split_at(resume.len() - 1);
    old_connection.write_all(prefix).await.unwrap();

    let (status, stopped) =
        http_req(port, Method::POST, SWITCH, Some(json!({ "active": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        stopped,
        json!({ "ok": true, "killSwitch": true, "revision": 2 })
    );
    old_connection.write_all(last_byte).await.unwrap();
    let mut response = String::new();
    old_connection.read_to_string(&mut response).await.unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap();
    assert_eq!(head.split_ascii_whitespace().nth(1), Some("409"));
    assert_eq!(
        serde_json::from_str::<Value>(body).unwrap()["error"]["code"],
        "factory_revision_conflict"
    );

    for patch in [
        stale_settings,
        json!({ "factory": null }),
        json!({ "factory": false }),
        json!({ "factory": [] }),
        json!({ "factory": { "killSwitch": false } }),
        json!({ "factory": { "killSwitch": true } }),
        json!({ "factory": { "killSwitchRevision": 1 }, "theme": "dark" }),
    ] {
        let (status, error) = http_req(port, Method::PATCH, "/api/settings", Some(patch)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(error["error"]["code"], "invalid_settings_patch");
    }
    for (payload, expected_status, code) in [
        (
            json!({ "on": false }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "active": false }),
            StatusCode::CONFLICT,
            "factory_revision_required",
        ),
        (
            json!({ "active": false, "expectedRevision": "2" }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
        (
            json!({ "active": false, "expectedRevision": -1 }),
            StatusCode::BAD_REQUEST,
            "invalid_request",
        ),
    ] {
        let (status, error) = http_req(port, Method::POST, SWITCH, Some(payload)).await;
        assert_eq!(status, expected_status);
        assert_eq!(error["error"]["code"], code);
    }
    let (status, error) = http_req_with_token(
        port,
        Method::POST,
        SWITCH,
        Some(json!({ "active": false, "expectedRevision": 2 })),
        "invalid-test-token",
    )
    .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
    assert_eq!(error["error"]["code"], "unauthorized");
    let (status, provider) = http_req(
        port,
        Method::PATCH,
        "/api/providers/gemini",
        Some(json!({
            "enabled": false, "factory": { "killSwitch": false, "killSwitchRevision": 0 }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(provider["disabled"], json!(["gemini"]));
    let (status, updated) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "factory": { "lessonsAutoInject": false }, "locale": "en"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(updated["theme"], "light");
    assert_eq!(updated["locale"], "en");
    assert_eq!(updated["providers"]["disabled"], json!(["gemini"]));
    assert_eq!(
        updated["factory"],
        json!({
            "enabled": true, "killSwitch": true, "killSwitchRevision": 2, "lessonsAutoInject": false
        })
    );
    server.shutdown().await;

    let server = spawn_in_process_server(&root, None).await;
    let port = server.port();
    assert_eq!(
        http_req(port, Method::GET, SWITCH, None).await,
        (StatusCode::OK, stopped)
    );
    let (status, snapshot) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snapshot["settings"], updated);
    let resume = || {
        http_req(
            port,
            Method::POST,
            SWITCH,
            Some(json!({ "active": false, "expectedRevision": 2 })),
        )
    };
    let (a, b) = tokio::join!(resume(), resume());
    let (released, conflict) = if a.0 == StatusCode::OK {
        (a, b)
    } else {
        (b, a)
    };
    assert_eq!(
        released,
        (
            StatusCode::OK,
            json!({ "ok": true, "killSwitch": false, "revision": 3 })
        )
    );
    assert_eq!(conflict.0, StatusCode::CONFLICT);
    assert_eq!(conflict.1["error"]["code"], "factory_revision_conflict");
    assert_eq!(http_req(port, Method::GET, SWITCH, None).await, released);
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn global_factory_migrates_legacy_state_and_fails_closed_on_unreadable_settings() {
    const SWITCH: &str = "/api/factory/kill-switch";
    let root = unique_temp_dir("factory-legacy-settings");
    let data = root.join("data");
    fs::create_dir_all(&data).unwrap();
    let file = data.join("settings.json");
    fs::write(
        &file,
        br#"{"factory":{"killSwitch":true},"custom":{"keep":7}}"#,
    )
    .unwrap();
    let server = spawn_in_process_server(&root, None).await;
    let port = server.port();
    let state = json!({ "ok": true, "killSwitch": true, "revision": 0 });
    assert_eq!(
        http_req(port, Method::GET, SWITCH, None).await,
        (StatusCode::OK, state)
    );
    let (status, changed) =
        http_req(port, Method::POST, SWITCH, Some(json!({ "active": true }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        changed,
        json!({ "ok": true, "killSwitch": true, "revision": 1 })
    );
    let persisted: Value = serde_json::from_slice(&fs::read(&file).unwrap()).unwrap();
    assert_eq!(persisted["custom"], json!({ "keep": 7 }));
    assert_eq!(persisted["factory"]["killSwitchRevision"], 1);
    for invalid in [
        "{",
        r#"{"factory":{"killSwitch":true,"killSwitchRevision":"1"}}"#,
    ] {
        fs::write(&file, invalid).unwrap();
        for (method, path, body) in [
            (Method::GET, SWITCH, None),
            (Method::GET, "/api/settings", None),
            (
                Method::POST,
                SWITCH,
                Some(json!({ "active": false, "expectedRevision": 0 })),
            ),
            (
                Method::PATCH,
                "/api/settings",
                Some(json!({ "theme": "dark" })),
            ),
        ] {
            let (status, error) = http_req(port, method, path, body).await;
            assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
            assert_eq!(error["error"]["code"], "database_error");
            assert_eq!(fs::read_to_string(&file).unwrap(), invalid);
        }
    }
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn workflow_progress_project_stop_rejects_invalid_body_without_changing_loop() {
    let root = unique_temp_dir("factory-project-stop");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).unwrap();
    let server = spawn_in_process_server(&root, None).await;
    let port = server.port();
    let (status, project) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name": "Factory Stop", "path": repo})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let id = project["project"]["id"].as_str().unwrap();
    let factory = format!("/api/projects/{id}/factory");
    let stop = format!("/api/projects/{id}/kill-switch");
    let (status, before) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    for (body, expected) in [
        (json!({"active": "false"}), StatusCode::BAD_REQUEST),
        (json!({"active": null}), StatusCode::BAD_REQUEST),
        (json!({"activ": false}), StatusCode::BAD_REQUEST),
        (json!({"on": false}), StatusCode::BAD_REQUEST),
        (
            json!({"active": true, "on": false}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"mode": "now", "typo": true}),
            StatusCode::BAD_REQUEST,
        ),
        (json!({"drainLimitMin": 60}), StatusCode::BAD_REQUEST),
        (
            json!({"mode": "drain", "drainLimitMin": 0}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"mode": "drain", "drainLimitMin": 10081}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"mode": "drain", "drainLimitMin": 1.5}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        let (status, _) = http_req(port, Method::POST, &stop, Some(body)).await;
        assert_eq!(status, expected);
        let (status, after) = http_req(port, Method::GET, &factory, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(after, before);
    }
    let (status, manual_drain) =
        http_req(port, Method::POST, &stop, Some(json!({"mode": "drain"}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{manual_drain}");
    assert_eq!(manual_drain["error"]["code"], "drain_unavailable");
    let (status, after) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after, before);

    let state = server.state();
    let db = state.db.as_ref().expect("db");
    db.patch_settings_json(&root.join("data"), &json!({"factory": {"enabled": true}}))
        .expect("enable factory");
    db.set_project_factory_mode_at(
        id,
        "software_factory",
        Some(&json!({ "dailyBudgetUsd": 10.0 })),
        1_764_892_800,
    )
    .expect("set software_factory");

    let (status, drained) = http_req(
        port,
        Method::POST,
        &stop,
        Some(json!({"mode": "drain", "drainLimitMin": 30})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{drained}");
    assert_eq!(drained["on"], true);
    assert_eq!(drained["stoppedSessions"], json!([]));
    assert_eq!(drained["draining"], false);
    assert_eq!(drained["inFlight"], 0);
    assert_eq!(drained["killSwitch"], true);
    assert_eq!(drained["state"], "stopped");
    let (status, after) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after["loop"]["state"], "stopped");
    assert!(after["drain"].is_null());

    let (status, resumed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{id}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resumed}");

    let (status, gks_on) = http_req(
        port,
        Method::POST,
        "/api/factory/kill-switch",
        Some(json!({"active": true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gks_on}");
    let gks_rev = gks_on["revision"].as_u64().expect("global ks revision");
    let (status, gks_drain) =
        http_req(port, Method::POST, &stop, Some(json!({"mode": "drain"}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{gks_drain}");
    assert_eq!(gks_drain["error"]["code"], "drain_unavailable");
    let (status, gks_off) = http_req(
        port,
        Method::POST,
        "/api/factory/kill-switch",
        Some(json!({"active": false, "expectedRevision": gks_rev})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{gks_off}");

    let item = af_factory_core::ItemState {
        id: "http-drain-1".to_string(),
        issue: af_factory_core::IssueRef {
            repo: "acme/demo".to_string(),
            number: 11,
            title: "In-flight item".to_string(),
            author: "maintainer".to_string(),
            labels: Vec::new(),
            created_at: 1_764_892_800,
        },
        work_type: Some(af_factory_core::WorkType::Bug),
        trust: Some(af_factory_core::TrustKind::Trusted),
        last_request_id: Some("req-11".to_string()),
        protected_touched: false,
        retry_count: 0,
        fix_attempts: 0,
        revise_feedback: None,
        previous_prs: Vec::new(),
        previous_runs: Vec::new(),
        spec_approval: None,
        provider: Some("codex".to_string()),
        post_merge: None,
        data: af_factory_core::StageData::Building {
            request_id: "req-11".to_string(),
            run: Some("run-11".to_string()),
        },
    };
    db.insert_factory_item_from_issue(
        id,
        &item,
        &af_factory_core::ItemEvent::IssueSeen {
            trusted: true,
            work_type: af_factory_core::WorkType::Bug,
            request_id: Some("req-11".to_string()),
        },
        "2026-12-05T00:00:00Z",
    )
    .expect("seed in-flight item");

    let (status, draining) = http_req(
        port,
        Method::POST,
        &stop,
        Some(json!({"mode": "drain", "drainLimitMin": 30})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draining}");
    assert_eq!(draining["on"], false);
    assert_eq!(draining["stoppedSessions"], json!([]));
    assert_eq!(draining["draining"], true);
    assert_eq!(draining["inFlight"], 1);
    assert_eq!(draining["killSwitch"], false);
    assert_eq!(draining["state"], "draining");
    assert_eq!(draining["drain"]["inFlight"], 1);
    assert_eq!(draining["drain"]["total"], 1);
    assert!(draining["drain"]["deadline"].is_string());

    let (status, active_view) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(active_view["loop"]["state"], "draining");
    assert_eq!(active_view["drain"]["inFlight"], 1);
    assert_eq!(active_view["drain"]["total"], 1);

    let (status, resume_during_drain) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{id}/factory/resume"),
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{resume_during_drain}");
    assert_eq!(resume_during_drain["killSwitch"], false);
    assert_eq!(resume_during_drain["state"], "idle");
    let (status, after_resume) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    assert!(after_resume["drain"].is_null());

    let (status, draining_again) = http_req(
        port,
        Method::POST,
        &stop,
        Some(json!({"mode": "drain", "drainLimitMin": null})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{draining_again}");
    assert_eq!(draining_again["draining"], true);
    assert!(draining_again["drain"]["deadline"].is_null());

    let (status, escalated) =
        http_req(port, Method::POST, &stop, Some(json!({"mode": "now"}))).await;
    assert_eq!(status, StatusCode::OK, "{escalated}");
    assert_eq!(escalated["on"], true);
    assert_eq!(escalated["draining"], false);
    assert_eq!(escalated["inFlight"], 0);
    assert_eq!(escalated["killSwitch"], true);
    assert_eq!(escalated["state"], "stopped");
    let (status, after_now) = http_req(port, Method::GET, &factory, None).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(after_now["loop"]["state"], "stopped");
    assert!(after_now["drain"].is_null());

    db.archive_project(id).expect("archive project");
    let (status, archived_drain) =
        http_req(port, Method::POST, &stop, Some(json!({"mode": "drain"}))).await;
    assert_eq!(status, StatusCode::CONFLICT, "{archived_drain}");
    assert_eq!(archived_drain["error"]["code"], "project_archived");

    server.shutdown().await;
    let _ = fs::remove_dir_all(root);
}

fn record_completed_turn(db: &DeskDb, session: &str, evidence: Option<&Value>) -> String {
    let turn = db
        .append_session_turn_message(
            session,
            "messages",
            &json!({"text": "Inspect files"}),
            TurnOrigin::Host,
        )
        .expect("create turn");
    let id = turn["turnId"].as_str().expect("turn id");
    db.complete_session_turn(
        session,
        turn["threadId"].as_str().expect("thread id"),
        id,
        "Reply",
        None,
        evidence.cloned(),
    )
    .expect("complete turn");
    id.to_owned()
}

async fn request_session_diff(port: u16, session: &str) -> (StatusCode, Value) {
    http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{session}/diff"),
        Some(json!({"kind": "session"})),
    )
    .await
}

async fn request_turn_diff(port: u16, session: &str, turn: &str) -> (StatusCode, Value) {
    http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{session}/diff"),
        Some(json!({"kind": "turn", "turnId": turn})),
    )
    .await
}

#[tokio::test]
async fn turn_diff_keeps_recorded_patches_separate_from_the_dirty_worktree() {
    let root = unique_temp_dir("turn-diff-worktree");
    let server = spawn_in_process_server(&root, None).await;
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    let path = repo.join("shared.txt");
    fs::write(&path, "baseline\n").unwrap();
    for args in [&["init"][..], &["add", "shared.txt"]] {
        assert!(
            af_desk_server::git_env::git_std_command()
                .args(args)
                .current_dir(&repo)
                .output()
                .unwrap()
                .status
                .success()
        );
    }
    fs::write(&path, "unrelated working tree change\n").unwrap();
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).unwrap();
    let (session, _) = db
        .create_session(
            &json!({"cwd": repo}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap();
    let first = json!({"files": [
        {"path":"shared.txt","action":"read","state":"read"},
        {"path":"shared.txt","action":"edit","state":"applied","patch":"@@ -1 +1 @@\n-old\n+first\n"}
    ], "truncated":false});
    let second = json!({"files": [
        {"path":"shared.txt","action":"edit","state":"applied","patch":"@@ -1 +1 @@\n-first\n+second\n"}
    ], "truncated":false});
    let t1 = record_completed_turn(&db, &session.id, Some(&first));
    let t2 = record_completed_turn(&db, &session.id, Some(&second));
    drop(db);

    let (status, current) = http_req(
        server.port(),
        Method::POST,
        &format!("/api/sessions/{}/diff", session.id),
        Some(json!({"kind":"uncommitted"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        current["diff"]
            .as_str()
            .unwrap()
            .contains("+unrelated working tree change")
    );
    let (status, history) = request_session_diff(server.port(), &session.id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(history["scope"], json!({"kind":"session"}));
    assert_eq!(history["source"], "recordedEvidence");
    assert!(history.get("diff").is_none());
    assert_eq!(
        history["fileEvidence"],
        json!({
            "files": [first["files"][0], first["files"][1], second["files"][0]], "truncated":false
        })
    );
    assert_eq!(history["files"].as_array().unwrap().len(), 2);
    let served = |record: &Value| {
        format!(
            "diff --git a/shared.txt b/shared.txt\n--- a/shared.txt\n+++ b/shared.txt\n{}",
            record["patch"].as_str().unwrap()
        )
    };
    assert_eq!(history["files"][0]["patch"], served(&first["files"][1]));
    assert_eq!(history["files"][1]["patch"], served(&second["files"][0]));
    for (turn, evidence, index) in [(&t2, &second, 0), (&t1, &first, 1)] {
        let (status, body) = request_turn_diff(server.port(), &session.id, turn).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["scope"], json!({"kind":"turn","turnId":turn}));
        assert_eq!(body["fileEvidence"], *evidence);
        assert_eq!(
            body["files"],
            json!([{
                "path":"shared.txt", "change":"modify", "patch":served(&evidence["files"][index]),
                "additions":1, "deletions":1, "binary":false
            }])
        );
    }
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn turn_diff_without_a_workdir_distinguishes_missing_evidence_from_missing_patches() {
    let root = unique_temp_dir("turn-diff-missing");
    let server = spawn_in_process_server(&root, None).await;
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).unwrap();
    let input = json!({"cwd":root.join("removed-worktree")});
    let (session, _) = db
        .create_session(&input, af_desk_db::UsageInitiatorKind::Unknown)
        .unwrap();
    let (other, _) = db
        .create_session(&input, af_desk_db::UsageInitiatorKind::Unknown)
        .unwrap();
    let evidence = json!({"files": [
        {"path":"missing","action":"edit","state":"applied"},
        {"path":"empty","action":"add","state":"applied","patch":""},
        {"path":"draft","action":"edit","state":"proposed","patch":"+draft"},
        {"path":"incomplete","action":"delete","state":"applied","patch":"-part","patchTruncated":true},
        {"path":"unconfirmed","action":"rename","state":"reported","patch":"+reported"}
    ], "truncated":true});
    let recorded = record_completed_turn(&db, &session.id, Some(&evidence));
    let legacy = record_completed_turn(&db, &session.id, None);
    drop(db);

    let (status, body) = request_turn_diff(server.port(), &session.id, &recorded).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(body["fileEvidence"], evidence);
    assert_eq!(
        body["files"],
        json!([{
            "path":"empty", "change":"add",
            "patch":"diff --git a/empty b/empty\n--- /dev/null\n+++ b/empty",
            "additions":0, "deletions":0, "binary":false
        }])
    );
    let (status, body) = request_turn_diff(server.port(), &session.id, &legacy).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "turn_file_evidence_unavailable");
    for (sid, turn) in [
        (other.id.as_str(), recorded.as_str()),
        (session.id.as_str(), "missing-turn"),
        ("missing-session", recorded.as_str()),
    ] {
        let (status, body) = request_turn_diff(server.port(), sid, turn).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        assert!(body.get("fileEvidence").is_none());
    }
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn turn_diff_aggregates_same_turn_messages_and_error_items_in_position_order() {
    let root = unique_temp_dir("turn-diff-messages");
    let server = spawn_in_process_server(&root, None).await;
    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir())).unwrap();
    let (session, _) = db
        .create_session(
            &json!({"cwd": root.join("missing")}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap();
    let (status, body) = request_session_diff(server.port(), &session.id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "session_file_evidence_unavailable");
    let legacy = record_completed_turn(&db, &session.id, None);
    let (status, _) = request_session_diff(server.port(), &session.id).await;
    assert_eq!(status, StatusCode::CONFLICT);
    let empty = json!({"files":[], "truncated":false});
    let turn = record_completed_turn(&db, &session.id, Some(&empty));
    for (status, body) in [
        request_session_diff(server.port(), &session.id).await,
        request_turn_diff(server.port(), &session.id, &turn).await,
    ] {
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["fileEvidence"], empty);
        assert_eq!(body["files"], json!([]));
    }
    let record = |path: &str| json!({"path":path,"action":"read","state":"read"});
    db.with_conn(|conn| {
        for (id, pos, kind, path, thread) in [
            ("last", "13", "error", "third", ""),
            ("wrong", "9", "assistant_message", "wrong-thread", "other-thread"),
            ("middle", "12", "assistant_message", "second", ""),
            ("ignored", "11", "user_message", "not-assistant", ""),
            ("first", "10", "assistant_message", "first", ""),
        ] {
            let data = json!({"fileEvidence":{"files":[record(path)],"truncated":false}}).to_string();
            conn.execute(
                "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                 SELECT session_id, ?3, COALESCE(NULLIF(?7,''),thread_id), id, ?4, ?5, 'completed', ?6, started_at, started_at
                 FROM turns WHERE session_id = ?1 AND id = ?2",
                [session.id.as_str(), &turn, id, pos, kind, &data, thread],
            )?;
        }
        conn.execute(
            "UPDATE turns SET status = 'failed' WHERE session_id = ?1 AND id = ?2",
            [session.id.as_str(), &turn],
        )?;
        Ok(())
    }).unwrap();
    let side_turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({"text":"side","threadId":"side-thread"}),
            TurnOrigin::Host,
        )
        .unwrap();
    let side_id = side_turn["turnId"].as_str().unwrap();
    db.complete_session_turn(
        &session.id,
        "side-thread",
        side_id,
        "side reply",
        None,
        Some(json!({"files":[record("side")],"truncated":true})),
    )
    .unwrap();
    assert_eq!(
        request_turn_diff(server.port(), &session.id, &legacy)
            .await
            .0,
        StatusCode::CONFLICT
    );
    let (status, body) = request_turn_diff(server.port(), &session.id, &turn).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["fileEvidence"],
        json!({
            "files":[record("first"), record("second"), record("third")], "truncated":false
        })
    );
    let (status, body) = request_session_diff(server.port(), &session.id).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        body["fileEvidence"],
        json!({
            "files":[record("first"), record("second"), record("third"), record("side")], "truncated":true
        })
    );
    assert_eq!(
        request_session_diff(server.port(), "absent").await.0,
        StatusCode::NOT_FOUND
    );
    drop(db);
    server.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

struct SubprocessServer {
    child: Child,
    port: u16,
    data_dir: PathBuf,
}

impl SubprocessServer {
    fn port(&self) -> u16 {
        self.port
    }
}

impl Drop for SubprocessServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn spawn_server_subprocess(root: &Path, extra_env: &[(&str, String)]) -> SubprocessServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let home_dir = root.join("home");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&home_dir).expect("home dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.env("HOME", &home_dir)
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1");
    for (k, v) in extra_env {
        cmd.env(k, v);
    }
    let mut child = cmd
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_home.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server subprocess");

    let stdout = child.stdout.take().expect("stdout pipe");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    let port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
            drop(stream);
            let (status, _) = http_req(port, Method::GET, "/api/health", None).await;
            if status == StatusCode::OK {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "subprocess server failed health check"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    SubprocessServer {
        child,
        port,
        data_dir,
    }
}

async fn connect_and_subscribe_ws(port: u16, from_seq: i64) -> WsClient {
    let url = format!("ws://127.0.0.1:{port}/ws");
    let mut req = url.into_client_request().expect("ws client request");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("connect /ws");
    let hello = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("hello timeout")
        .expect("hello frame")
        .expect("hello ok");
    let hello_json: Value =
        serde_json::from_str(hello.to_text().expect("hello text")).expect("parse hello json");
    assert_eq!(hello_json["type"], "hello");

    ws.send(Message::Text(
        json!({ "type": "subscribe", "fromSeq": from_seq })
            .to_string()
            .into(),
    ))
    .await
    .expect("send subscribe");
    ws
}

async fn wait_for_ws_events<F>(
    ws: &mut WsClient,
    collected: &mut Vec<Value>,
    timeout: Duration,
    mut predicate: F,
) where
    F: FnMut(&[Value]) -> bool,
{
    if predicate(collected) {
        return;
    }
    let deadline = tokio::time::Instant::now() + timeout;
    loop {
        let now = tokio::time::Instant::now();
        assert!(
            now < deadline,
            "timed out waiting for expected WS events; received so far: {collected:?}"
        );
        let remaining = deadline - now;
        let frame = tokio::time::timeout(remaining, ws.next())
            .await
            .expect("ws frame timeout")
            .expect("ws stream open")
            .expect("ws frame ok");
        if let Message::Text(txt) = frame
            && let Ok(parsed) = serde_json::from_str::<Value>(&txt)
            && parsed.get("type").and_then(Value::as_str) == Some("events")
            && let Some(arr) = parsed.get("events").and_then(Value::as_array)
        {
            collected.extend(arr.iter().cloned());
            if predicate(collected) {
                return;
            }
        }
    }
}

async fn wait_for_turn_completed(port: u16, session_id: &str, expected_assistant_count: usize) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (st, detail) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let items = detail["items"].as_array().expect("items array");
        let assistant_count = items
            .iter()
            .filter(|rec| rec["item"]["kind"].as_str() == Some("assistant_message"))
            .count();
        let status = detail["session"]["status"].as_str();
        if assistant_count >= expected_assistant_count && status == Some("idle") {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn did not complete in time; status={status:?}, assistant_count={assistant_count}, items={items:?}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn write_recording_turn_cli(path: &Path, log_file: &Path) {
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
LOG_FILE="{}"
printf '%s
' "===TURN===" >> "$LOG_FILE"
printf 'PWD=%s
' "$(pwd)" >> "$LOG_FILE"
for arg in "$@"; do
  printf 'ARG=%s
' "$arg" >> "$LOG_FILE"
done
if [ "$1" = "acp" ]; then
  while IFS= read -r line; do
    printf 'RPC=%s
' "$line" >> "$LOG_FILE"
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '%s
' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"protocolVersion\":1}}}}"
        ;;
      *'"method":"session/new"'*)
        printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"sessionId\":\"agy-resume-tok-1\",\"modes\":{{\"availableModes\":[{{\"id\":\"default\"}},{{\"id\":\"plan\"}}]}},\"configOptions\":[{{\"id\":\"model\",\"options\":[{{\"value\":\"gemini-4-neon\"}}]}},{{\"id\":\"thought_level\",\"options\":[{{\"value\":\"low\"}},{{\"value\":\"medium\"}},{{\"value\":\"high\"}}]}}]}}}}"
        ;;
      *'"method":"session/set_mode"'*)
        printf '%s
' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"modeId\":\"plan\"}}}}"
        ;;
      *'"method":"session/set_config_option"'*)
        case "$line" in
          *'"configId":"mode"'*) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"configOptions\":[{{\"id\":\"mode\",\"currentValue\":\"plan\"}}]}}}}" ;;
          *) printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}" ;;
        esac
        ;;
      *'"method":"session/set_model"'*)
        printf '%s
' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}"
        ;;
      *'"method":"session/prompt"'*)
        printf '%s
' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-resume-tok-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"agy-acp-ok"}}}}}}}}'
        printf '%s
' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{\"stopReason\":\"end_turn\"}}}}"
        ;;
      *'"method":"session/close"'*)
        printf '%s
' "{{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{{}}}}"
        exit 0
        ;;
    esac
  done
  exit 0
fi
if [ "$1" = "exec" ]; then
  HAS_SKIP=0
  for arg in "$@"; do
    if [ "$arg" = "--skip-git-repo-check" ]; then
      HAS_SKIP=1
    fi
  done
  if [ "$HAS_SKIP" -ne 1 ]; then
    echo "missing --skip-git-repo-check" >&2
    exit 1
  fi
  printf '%s
' '{{"type":"thread.started","thread_id":"codex-resume-tok-1"}}'
  printf '%s
' '{{"type":"item.completed","item":{{"type":"agent_message","text":"codex-ok"}}}}'
  exit 0
fi
printf '%s
' '{{"result":"provider-ok","session_id":"cli-resume-tok-1","conversation_id":"agy-resume-tok-1"}}'
"#,
        log_file.display()
    );
    write_executable(path, &script);
}

fn read_recorded_turns(log_file: &Path) -> Vec<(String, Vec<String>)> {
    let raw = fs::read_to_string(log_file).unwrap_or_default();
    let mut turns = Vec::new();
    let mut current_pwd = String::new();
    let mut current_args = Vec::new();
    let mut in_turn = false;
    for line in raw.lines() {
        if line == "===TURN===" {
            if in_turn {
                turns.push((current_pwd, current_args));
            }
            in_turn = true;
            current_pwd = String::new();
            current_args = Vec::new();
        } else if let Some(pwd) = line.strip_prefix("PWD=") {
            current_pwd = pwd.to_string();
        } else if line.starts_with("RPC=") {
            continue;
        } else if let Some(arg) = line.strip_prefix("ARG=") {
            current_args.push(arg.to_string());
        } else if let Some(last) = current_args.last_mut() {
            last.push('\n');
            last.push_str(line);
        }
    }
    if in_turn {
        turns.push((current_pwd, current_args));
    }
    turns
}

fn read_recorded_turn_rpcs(log_file: &Path) -> Vec<Vec<Value>> {
    let raw = fs::read_to_string(log_file).unwrap_or_default();
    let mut turns = Vec::new();
    let mut current = Vec::new();
    let mut in_turn = false;
    for line in raw.lines() {
        if line == "===TURN===" {
            if in_turn {
                turns.push(current);
            }
            in_turn = true;
            current = Vec::new();
        } else if let Some(payload) = line.strip_prefix("RPC=")
            && let Ok(val) = serde_json::from_str::<Value>(payload)
        {
            current.push(val);
        }
    }
    if in_turn {
        turns.push(current);
    }
    turns
}

fn write_discovery_scripts(
    bin_dir: &Path,
    claude_payload_file: &Path,
    codex_payload_file: &Path,
    agy_payload_file: &Path,
) -> (PathBuf, PathBuf, PathBuf) {
    let claude_bin = bin_dir.join("claude");
    write_executable(
        &claude_bin,
        &format!(
            r#"#!/bin/sh
IFS= read -r _line
cat "{}"
printf '\n'
"#,
            claude_payload_file.display()
        ),
    );

    let codex_bin = bin_dir.join("codex");
    write_executable(
        &codex_bin,
        &format!(
            r#"#!/bin/sh
if [ "$1" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"serverInfo":{{"name":"fake-codex","version":"1.0"}}}}}}'
        ;;
      *'"method":"model/list"'*)
        cat "{}"
        printf '\n'
        exit 0
        ;;
    esac
  done
fi
exit 1
"#,
            codex_payload_file.display()
        ),
    );

    let agy_bin = bin_dir.join("agy");
    write_executable(
        &agy_bin,
        &format!(
            r#"#!/bin/sh
if [ "$1" = "models" ]; then
  cat "{}"
  exit 0
fi
exit 1
"#,
            agy_payload_file.display()
        ),
    );

    (claude_bin, codex_bin, agy_bin)
}

#[tokio::test]
async fn regression_1_agy_embedded_effort_never_passes_effort_flag_and_parses_no_efforts() {
    let parsed = parse_agy_models_output(
        "gemini-4-neon-high\tGemini 4 Neon (High)\ngemini-5-nova-xhigh\tGemini 5 Nova (Extra High)\n",
    )
    .expect("parse agy models");
    assert_eq!(parsed.len(), 2);
    for model in &parsed {
        assert_eq!(model["efforts"], json!([]));
        assert_eq!(model["defaultEffort"], Value::Null);
    }

    let root = unique_temp_dir("reg1-agy");
    let proj_dir = root.join("workspace");
    fs::create_dir_all(&proj_dir).expect("project dir");
    let log_file = root.join("cli.log");
    let fake_cli = root.join("fake-agy.sh");
    write_recording_turn_cli(&fake_cli, &log_file);

    let srv = spawn_in_process_server(&root, Some(fake_cli)).await;
    let port = srv.port();

    let (pst, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Agy Test", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(pst, StatusCode::CREATED);
    let project_id = proj_body["project"]["id"].as_str().expect("project id");

    let (cst_rejected, err_rejected) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "agy",
            "model": "gemini-4-neon-high",
            "effort": "medium",
            "purpose": "agy suffixed model rejects separate effort"
        })),
    )
    .await;
    assert_eq!(cst_rejected, StatusCode::BAD_REQUEST, "err={err_rejected}");
    assert_eq!(err_rejected["error"]["code"], "invalid_effort");

    let mut session_ids = Vec::new();
    for (model, effort, expected_thought) in [
        ("gemini-4-neon-high", Value::Null, "high"),
        ("gemini-4-neon", json!("low"), "low"),
    ] {
        let (cst, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "agy",
                "model": model,
                "effort": effort,
                "purpose": format!("agy model {model} effort {expected_thought}")
            })),
        )
        .await;
        assert_eq!(cst, StatusCode::CREATED, "body={created}");
        let sid = created["sessionId"].as_str().expect("session id");
        session_ids.push(sid.to_string());
        assert_eq!(created["session"]["effort"], effort);

        let (mst, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": format!("run with {expected_thought}") })),
        )
        .await;
        assert_eq!(mst, StatusCode::OK);
        wait_for_turn_completed(port, sid, 1).await;
    }

    let turns = read_recorded_turns(&log_file);
    let rpcs = read_recorded_turn_rpcs(&log_file);
    assert_eq!(turns.len(), 2);
    assert_eq!(rpcs.len(), 2);
    let expected_skills_dir =
        fs::canonicalize(root.join("data").join(READONLY_STAGED_SKILLS_DIR_NAME))
            .expect("canonical staged skills dir")
            .display()
            .to_string();
    for ((((_, args), turn_rpcs), expected_thought), sid) in turns
        .iter()
        .zip(&rpcs)
        .zip(["high", "low"])
        .zip(&session_ids)
    {
        let expected_attachments_dir = fs::canonicalize(
            root.join("data")
                .join("chat-attachments")
                .join("sessions-v2")
                .join(af_desk_db::write::sha256_lower_hex(sid.as_bytes())),
        )
        .expect("canonical session attachments dir")
        .display()
        .to_string();
        assert_eq!(
            args,
            &[
                "acp",
                "--stdio",
                "--process-per-session",
                "--add-dir",
                expected_attachments_dir.as_str(),
                "--add-dir",
                expected_skills_dir.as_str(),
            ]
        );
        assert!(
            !args
                .iter()
                .any(|a| a == "-p" || a == "--print" || a == "--effort")
        );
        assert!(
            turn_rpcs.iter().any(|rpc| {
                rpc["method"] == "session/set_config_option"
                    && rpc["params"]["configId"] == "model"
                    && rpc["params"]["value"] == "gemini-4-neon"
            }),
            "expected split model config option in rpcs: {turn_rpcs:?}"
        );
        assert!(
            turn_rpcs.iter().any(|rpc| {
                rpc["method"] == "session/set_config_option"
                    && rpc["params"]["configId"] == "thought_level"
                    && rpc["params"]["value"] == expected_thought
            }),
            "expected thought_level={expected_thought} in rpcs: {turn_rpcs:?}"
        );
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_2_all_three_providers_auto_discover_new_models_swr_v2_cache_and_ws_broadcast() {
    let root = unique_temp_dir("reg2-models");
    let bin_dir = root.join("bin");
    fs::create_dir_all(&bin_dir).expect("bin dir");

    let claude_payload = root.join("claude_models.json");
    let codex_payload = root.join("codex_models.json");
    let agy_payload = root.join("agy_models.tsv");

    fs::write(
        &claude_payload,
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "response": {
                    "models": [{
                        "value": "claude-opus-future-1",
                        "displayName": "Claude Opus Future 1",
                        "supportedEffortLevels": ["low", "medium", "hyper"]
                    }]
                }
            }
        })
        .to_string(),
    )
    .expect("write initial claude models");

    fs::write(
        &codex_payload,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "data": [{
                    "model": "gpt-99-codex-alpha",
                    "displayName": "GPT-99 Codex Alpha",
                    "supportedReasoningEfforts": [
                        { "reasoningEffort": "medium" },
                        { "reasoningEffort": "quantum" }
                    ],
                    "defaultReasoningEffort": "medium",
                    "isDefault": true
                }]
            }
        })
        .to_string(),
    )
    .expect("write initial codex models");

    fs::write(&agy_payload, "gemini-4-neon-high\tGemini 4 Neon High\n")
        .expect("write initial agy models");

    let (claude_bin, codex_bin, agy_bin) =
        write_discovery_scripts(&bin_dir, &claude_payload, &codex_payload, &agy_payload);

    let srv = spawn_server_subprocess(
        &root,
        &[
            ("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "0".to_string()),
            (
                "AFDESK_TEST_DISCOVERY_BIN_CLAUDE",
                claude_bin.display().to_string(),
            ),
            (
                "AFDESK_TEST_DISCOVERY_BIN_CODEX",
                codex_bin.display().to_string(),
            ),
            (
                "AFDESK_TEST_DISCOVERY_BIN_AGY",
                agy_bin.display().to_string(),
            ),
        ],
    )
    .await;

    let mut ws = connect_and_subscribe_ws(srv.port(), 0).await;
    let mut ws_events = Vec::new();
    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(10), |evs| {
        let mut seen = std::collections::HashSet::new();
        for ev in evs {
            if ev["type"].as_str() == Some("providers.updated")
                && ev["payload"]["status"].as_str() == Some("live")
                && let Some(p) = ev["payload"]["provider"].as_str()
            {
                seen.insert(p.to_string());
            }
        }
        seen.contains("claude") && seen.contains("codex")
    })
    .await;

    let (sst, snap) = http_req(srv.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(sst, StatusCode::OK);
    let providers = snap["runner"]["providers"]
        .as_array()
        .expect("providers array");
    let find_model_ids = |prov_id: &str| -> Vec<String> {
        providers
            .iter()
            .find(|p| p["id"].as_str() == Some(prov_id))
            .and_then(|p| p["models"].as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|m| m["id"].as_str().map(ToString::to_string))
                    .collect()
            })
            .unwrap_or_default()
    };
    assert_eq!(find_model_ids("claude"), vec!["claude-opus-future-1"]);
    assert_eq!(find_model_ids("codex"), vec!["gpt-99-codex-alpha"]);
    assert!(find_model_ids("agy").is_empty());
    assert_eq!(
        providers
            .iter()
            .find(|p| p["id"].as_str() == Some("agy"))
            .expect("agy provider")["capabilities"]["discoveryStatus"],
        "pending"
    );

    let claude_efforts = providers
        .iter()
        .find(|p| p["id"].as_str() == Some("claude"))
        .expect("claude provider")["models"][0]["efforts"]
        .clone();
    assert_eq!(claude_efforts, json!(["low", "medium", "hyper"]));
    let codex_efforts = providers
        .iter()
        .find(|p| p["id"].as_str() == Some("codex"))
        .expect("codex provider")["models"][0]["efforts"]
        .clone();
    assert_eq!(codex_efforts, json!(["medium", "quantum"]));

    let cache_json: Value = serde_json::from_str(
        &fs::read_to_string(srv.data_dir.join("provider-models-cache.json"))
            .expect("read cache file"),
    )
    .expect("parse cache json");
    assert_eq!(cache_json["version"], 2);

    fs::write(
        &claude_payload,
        json!({
            "type": "control_response",
            "response": {
                "subtype": "success",
                "response": {
                    "models": [{
                        "value": "claude-sonnet-future-2",
                        "displayName": "Claude Sonnet Future 2",
                        "supportedEffortLevels": ["medium", "ultra"]
                    }]
                }
            }
        })
        .to_string(),
    )
    .expect("update claude models");

    fs::write(
        &codex_payload,
        json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "data": [{
                    "model": "gpt-100-codex-omega",
                    "displayName": "GPT-100 Codex Omega",
                    "supportedReasoningEfforts": [{ "reasoningEffort": "extreme" }],
                    "defaultReasoningEffort": "extreme",
                    "isDefault": true
                }]
            }
        })
        .to_string(),
    )
    .expect("update codex models");

    fs::write(&agy_payload, "gemini-6-quasar-high\tGemini 6 Quasar High\n")
        .expect("update agy models");

    let prior_count = ws_events.len();
    for (prov, expected_id) in [
        ("claude", "claude-sonnet-future-2"),
        ("codex", "gpt-100-codex-omega"),
        ("agy", "gemini-6-quasar-high"),
    ] {
        let (rst, refreshed) = http_req(
            srv.port(),
            Method::POST,
            &format!("/api/providers/{prov}/refresh-models"),
            None,
        )
        .await;
        assert_eq!(rst, StatusCode::OK);
        assert_eq!(refreshed["status"], "live");
        assert_eq!(refreshed["models"][0]["id"], expected_id);
    }

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let mut refreshed_provs = std::collections::HashSet::new();
        for ev in &evs[prior_count..] {
            if ev["type"].as_str() == Some("providers.updated")
                && ev["payload"]["reason"].as_str() == Some("refresh")
                && let Some(p) = ev["payload"]["provider"].as_str()
            {
                refreshed_provs.insert(p.to_string());
            }
        }
        refreshed_provs.contains("claude")
            && refreshed_provs.contains("codex")
            && refreshed_provs.contains("agy")
    })
    .await;

    let swr_data_dir = root.join("swr-data");
    fs::create_dir_all(&swr_data_dir).expect("swr data dir");
    fs::write(
        swr_data_dir.join("provider-models-cache.json"),
        json!({
            "version": 1,
            "providers": {
                "claude": {
                    "provider": "claude",
                    "fingerprint": { "binaryPath": claude_bin.display().to_string(), "fileSizeBytes": 1, "mtimeUnixSecs": 1 },
                    "status": "live",
                    "fetchedAt": "2099-01-01T00:00:00Z",
                    "models": [{ "id": "stale-v1-model", "label": "Stale" }]
                }
            }
        })
        .to_string(),
    )
    .expect("write v1 cache");

    let swr_path = format!("{}:/usr/bin:/bin", bin_dir.display());
    let notified: Arc<Mutex<Vec<ProvidersUpdatedEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let notified_clone = Arc::clone(&notified);
    let swr_cache = Arc::new(ModelDiscoveryCache::new_with_env(
        Some(&swr_data_dir),
        Some(root.join("home")),
        Some(swr_path.clone()),
    ));
    swr_cache.set_on_updated(Some(Arc::new(move |ev| {
        let store = Arc::clone(&notified_clone);
        Box::pin(async move {
            if let Ok(mut guard) = store.lock() {
                guard.push(ev);
            }
        })
    })));

    let initial_swr_snap = swr_cache.snapshot_providers(&swr_data_dir, &[]);
    assert!(
        initial_swr_snap
            .iter()
            .all(|p| p["capabilities"]["discoveryStatus"] == "pending"),
        "v1 cache must be invalidated on load: {initial_swr_snap:?}"
    );

    swr_cache.trigger_background_refresh_if_needed(&swr_data_dir, &[]);
    let swr_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let done_provs: std::collections::HashSet<String> = notified
            .lock()
            .expect("lock notified")
            .iter()
            .filter(|e| e.status == "live")
            .map(|e| e.provider.clone())
            .collect();
        if done_provs.contains("claude") && done_provs.contains("codex") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < swr_deadline,
            "SWR background refresh did not notify claude and codex"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let agy_notified_in_bg = notified
        .lock()
        .expect("lock notified")
        .iter()
        .any(|e| e.provider == "agy");
    assert!(!agy_notified_in_bg);
    let manual_agy_swr = swr_cache.refresh_provider(&swr_data_dir, "agy", &[]).await;
    assert_eq!(manual_agy_swr.status, "live");

    let stale_ts = (chrono::Utc::now() - chrono::Duration::minutes(20)).to_rfc3339();
    let mut persisted: Value = serde_json::from_str(
        &fs::read_to_string(swr_data_dir.join("provider-models-cache.json"))
            .expect("read v2 cache"),
    )
    .expect("parse v2 cache");
    for prov in ["claude", "codex", "agy"] {
        persisted["providers"][prov]["fetchedAt"] = Value::String(stale_ts.clone());
    }
    fs::write(
        swr_data_dir.join("provider-models-cache.json"),
        persisted.to_string(),
    )
    .expect("write stale v2 cache");

    fs::write(&agy_payload, "gemini-7-pulsar-high\tGemini 7 Pulsar High\n")
        .expect("update agy models for ttl expiry");

    let ttl_notified: Arc<Mutex<Vec<ProvidersUpdatedEvent>>> = Arc::new(Mutex::new(Vec::new()));
    let ttl_clone = Arc::clone(&ttl_notified);
    let ttl_cache = Arc::new(ModelDiscoveryCache::new_with_env(
        Some(&swr_data_dir),
        Some(root.join("home")),
        Some(swr_path),
    ));
    ttl_cache.set_on_updated(Some(Arc::new(move |ev| {
        let store = Arc::clone(&ttl_clone);
        Box::pin(async move {
            if let Ok(mut guard) = store.lock() {
                guard.push(ev);
            }
        })
    })));
    ttl_cache.trigger_background_refresh_if_needed(&swr_data_dir, &[]);

    let ttl_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let done_provs: std::collections::HashSet<String> = ttl_notified
            .lock()
            .expect("lock ttl notified")
            .iter()
            .filter(|e| e.status == "live")
            .map(|e| e.provider.clone())
            .collect();
        if done_provs.contains("claude") && done_provs.contains("codex") {
            break;
        }
        assert!(
            tokio::time::Instant::now() < ttl_deadline,
            "SWR TTL refresh did not notify claude and codex"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    let snap_before_manual_agy = ttl_cache.snapshot_providers(&swr_data_dir, &[]);
    assert_eq!(
        snap_before_manual_agy
            .iter()
            .find(|p| p["id"].as_str() == Some("agy"))
            .and_then(|p| p["models"][0]["id"].as_str()),
        Some("gemini-6-quasar-high")
    );
    let manual_agy_ttl = ttl_cache.refresh_provider(&swr_data_dir, "agy", &[]).await;
    assert_eq!(manual_agy_ttl.status, "live");
    assert_eq!(manual_agy_ttl.models[0]["id"], "gemini-7-pulsar-high");

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_3_codex_exec_and_resume_include_skip_git_repo_check_in_non_git_and_home_dirs() {
    let root = unique_temp_dir("reg3-codex-nongit");
    let nongit_proj = root.join("plain-folder");
    fs::create_dir_all(&nongit_proj).expect("non-git project dir");
    assert!(!nongit_proj.join(".git").exists());

    let log_file = root.join("codex.log");
    let fake_cli = root.join("fake-codex.sh");
    write_recording_turn_cli(&fake_cli, &log_file);

    let srv = spawn_in_process_server(&root, Some(fake_cli)).await;
    let port = srv.port();

    let (pst, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Plain Folder", "path": nongit_proj.display().to_string() })),
    )
    .await;
    assert_eq!(pst, StatusCode::CREATED);
    let project_id = proj_body["project"]["id"].as_str().expect("project id");

    let (cst, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "model": "gpt-5.4",
            "purpose": "non-git codex check"
        })),
    )
    .await;
    assert_eq!(cst, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("session id");

    let (m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "first non-git turn" })),
    )
    .await;
    assert_eq!(m1, StatusCode::OK);
    wait_for_turn_completed(port, sid, 1).await;

    let (m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "second resumed non-git turn" })),
    )
    .await;
    assert_eq!(m2, StatusCode::OK);
    wait_for_turn_completed(port, sid, 2).await;

    let (ost, orch) = http_req(
        port,
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(json!({ "provider": "codex", "model": "gpt-5.4" })),
    )
    .await;
    assert_eq!(ost, StatusCode::OK);
    let orch_id = orch["session"]["id"].as_str().expect("orchestrator id");

    let (om1, _) = http_req(
        port,
        Method::POST,
        "/api/orchestration/orchestrator/messages",
        Some(json!({ "text": "home status check" })),
    )
    .await;
    assert_eq!(om1, StatusCode::OK);
    wait_for_turn_completed(port, orch_id, 1).await;

    let turns = read_recorded_turns(&log_file);
    assert_eq!(turns.len(), 3);

    assert!(turns[0].1.starts_with(&[
        "exec".to_string(),
        "--json".to_string(),
        "--skip-git-repo-check".to_string()
    ]));
    assert!(turns[1].1.starts_with(&[
        "exec".to_string(),
        "resume".to_string(),
        "codex-resume-tok-1".to_string(),
        "--json".to_string(),
        "--skip-git-repo-check".to_string()
    ]));
    assert!(
        turns[2].1.iter().any(|arg| arg == "--skip-git-repo-check"),
        "Home orchestrator codex exec must pass --skip-git-repo-check: {:?}",
        turns[2].1
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_4_pm_and_orchestrator_inject_role_prompts_without_polluting_db_messages() {
    let root = unique_temp_dir("reg4-roles");
    let alpha_dir = root.join("alpha-service");
    let beta_dir = root.join("beta-mobile");
    fs::create_dir_all(&alpha_dir).expect("alpha dir");
    fs::create_dir_all(&beta_dir).expect("beta dir");

    let log_file = root.join("roles.log");
    let fake_cli = root.join("fake-roles.sh");
    write_recording_turn_cli(&fake_cli, &log_file);

    let srv = spawn_in_process_server(&root, Some(fake_cli)).await;
    let port = srv.port();

    let (_, p1) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "id": "alpha", "name": "Alpha Service", "path": alpha_dir.display().to_string() })),
    )
    .await;
    let alpha_id = p1["project"]["id"].as_str().expect("alpha id");

    let (_, _) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(
            json!({ "id": "beta", "name": "Beta Mobile", "path": beta_dir.display().to_string() }),
        ),
    )
    .await;

    for provider in ["claude", "codex"] {
        let (_, pm_sess) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": alpha_id,
                "role": "pm",
                "provider": provider,
                "purpose": format!("pm-{provider}")
            })),
        )
        .await;
        let pm_id = pm_sess["sessionId"].as_str().expect("pm session id");
        let raw_msg = format!("PM status request for {provider}");
        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{pm_id}/messages"),
            Some(json!({ "text": raw_msg })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        wait_for_turn_completed(port, pm_id, 1).await;

        let (_, items_body) =
            http_req(port, Method::GET, &format!("/api/sessions/{pm_id}"), None).await;
        let user_item = items_body["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|rec| rec["item"]["kind"].as_str() == Some("user_message"))
            .expect("user item");
        let stored_text = user_item["item"]["input"]["text"]
            .as_str()
            .or_else(|| user_item["item"]["text"].as_str())
            .expect("stored user message text");
        assert_eq!(stored_text, raw_msg);
        assert!(!stored_text.contains("Role & Workspace Context"));

        if provider == "codex" {
            let (st2, _) = http_req(
                port,
                Method::POST,
                &format!("/api/sessions/{pm_id}/messages"),
                Some(json!({ "text": "PM follow-up on codex" })),
            )
            .await;
            assert_eq!(st2, StatusCode::OK);
            wait_for_turn_completed(port, pm_id, 2).await;
        }
    }

    let (pm_agy_st, pm_agy_err) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": alpha_id,
            "role": "pm",
            "provider": "agy",
            "purpose": "pm-agy"
        })),
    )
    .await;
    assert_eq!(pm_agy_st, StatusCode::SERVICE_UNAVAILABLE, "{pm_agy_err}");
    assert_eq!(pm_agy_err["error"]["code"], "capability_unavailable");
    assert_eq!(pm_agy_err["error"]["capability"], "providers.agy_read_only");

    for provider in ["claude", "codex"] {
        let (_, orch) = http_req(
            port,
            Method::POST,
            "/api/orchestration/orchestrator/start-fresh",
            Some(json!({ "provider": provider })),
        )
        .await;
        let orch_id = orch["session"]["id"].as_str().expect("orch id");
        let raw_msg = format!("Home summary for {provider}");
        let (st, _) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{orch_id}/messages"),
            Some(json!({ "text": raw_msg })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        wait_for_turn_completed(port, orch_id, 1).await;

        let (_, items_body) =
            http_req(port, Method::GET, &format!("/api/sessions/{orch_id}"), None).await;
        let user_item = items_body["items"]
            .as_array()
            .expect("items")
            .iter()
            .find(|rec| rec["item"]["kind"].as_str() == Some("user_message"))
            .expect("user item");
        let stored_text = user_item["item"]["input"]["text"]
            .as_str()
            .or_else(|| user_item["item"]["text"].as_str())
            .expect("stored user message text");
        assert_eq!(stored_text, raw_msg);
        assert!(!stored_text.contains("Role & Workspace Context"));
    }

    let (orch_agy_st, orch_agy_err) = http_req(
        port,
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(json!({ "provider": "agy" })),
    )
    .await;
    assert_eq!(
        orch_agy_st,
        StatusCode::SERVICE_UNAVAILABLE,
        "{orch_agy_err}"
    );
    assert_eq!(orch_agy_err["error"]["code"], "capability_unavailable");
    assert_eq!(
        orch_agy_err["error"]["capability"],
        "providers.agy_read_only"
    );

    let (_, worker) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": alpha_id,
            "role": "agent",
            "provider": "claude",
            "purpose": "worker-no-role-prompt",
            "startMeta": {"pinnedSkills": ["coding-and-review-principles"]}
        })),
    )
    .await;
    let worker_id = worker["sessionId"].as_str().expect("worker id");
    let (wst, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{worker_id}/messages"),
        Some(json!({ "text": "plain worker task" })),
    )
    .await;
    assert_eq!(wst, StatusCode::OK);
    wait_for_turn_completed(port, worker_id, 1).await;

    let turns = read_recorded_turns(&log_file);
    assert_eq!(turns.len(), 6);

    let pm_claude_args = &turns[0].1;
    let sys_idx = pm_claude_args
        .iter()
        .position(|a| a == "--append-system-prompt")
        .expect("claude PM --append-system-prompt");
    assert!(pm_claude_args[sys_idx + 1].contains("Nara Project Manager (PM)"));
    assert!(pm_claude_args[sys_idx + 1].contains("Alpha Service"));

    let pm_codex_first = turns[1].1.join("\n");
    assert!(pm_codex_first.contains("[Role & Workspace Context]"));
    assert!(pm_codex_first.contains("Nara Project Manager (PM)"));
    assert!(pm_codex_first.contains("Alpha Service"));

    let pm_codex_resumed = turns[2].1.join("\n");
    assert!(!pm_codex_resumed.contains("[Role & Workspace Context]"));

    let orch_claude_args = &turns[3].1;
    let osys_idx = orch_claude_args
        .iter()
        .position(|a| a == "--append-system-prompt")
        .expect("claude orchestrator --append-system-prompt");
    assert!(orch_claude_args[osys_idx + 1].contains("Nara Home Orchestrator"));
    let oprompt_idx = orch_claude_args
        .iter()
        .position(|a| a == "-p")
        .expect("claude orchestrator -p prompt");
    let orch_claude_user_prompt = &orch_claude_args[oprompt_idx + 1];
    assert!(orch_claude_user_prompt.contains("[Turn Context]"));
    assert!(orch_claude_user_prompt.contains("Alpha Service"));
    assert!(orch_claude_user_prompt.contains("Beta Mobile"));

    let orch_codex = turns[4].1.join("\n");
    assert!(orch_codex.contains("[Role & Workspace Context]"));
    assert!(orch_codex.contains("Nara Home Orchestrator"));
    assert!(orch_codex.contains("Alpha Service"));
    assert!(orch_codex.contains("Beta Mobile"));

    let worker_args = &turns[5].1;
    let wsys_idx = worker_args
        .iter()
        .position(|a| a == "--append-system-prompt")
        .expect("claude worker receives default response style");
    assert!(worker_args[wsys_idx + 1].contains("[Response Style]"));
    assert!(worker_args[wsys_idx + 1].contains("기본 응답 말투 (쉬운 설명 · 간결체)"));
    assert!(worker_args[wsys_idx + 1].contains("ASD-STE100"));
    assert!(!worker_args[wsys_idx + 1].contains("[Global Instructions]"));
    assert!(!worker_args[wsys_idx + 1].contains("[Auto-Loaded Stack Skills]"));
    let expected_skills_dir =
        fs::canonicalize(root.join("data").join(READONLY_STAGED_SKILLS_DIR_NAME))
            .expect("canonical worker staged skills dir");
    let expected_skills_dir_str = expected_skills_dir.display().to_string();
    assert!(
        worker_args
            .windows(2)
            .any(|w| w[0] == "--add-dir" && w[1] == expected_skills_dir_str),
        "expected worker --add-dir skills-readonly: {worker_args:?}"
    );
    let wprompt_idx = worker_args
        .iter()
        .position(|a| a == "-p")
        .expect("claude worker -p prompt");
    let worker_prompt = &worker_args[wprompt_idx + 1];
    let staged_principles_md = fs::read_dir(&expected_skills_dir)
        .expect("read staged skills dir")
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| {
            path.is_dir()
                && path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|name| name.starts_with("coding-and-review-principles@"))
        })
        .map(|dir| dir.join("SKILL.md"))
        .find(|skill_md| worker_prompt.contains(&skill_md.display().to_string()))
        .unwrap_or_else(|| {
            panic!(
                "expected worker prompt to reference staged coding-and-review-principles SKILL.md under {}: {worker_prompt}",
                expected_skills_dir.display()
            )
        });
    assert!(worker_prompt.contains("coding-and-review-principles@sha256:"));
    let staged_principles_body =
        fs::read_to_string(&staged_principles_md).expect("read staged coding principles SKILL.md");
    assert!(staged_principles_body.contains("10 Core Checks"));
    assert!(worker_prompt.ends_with("\n\n[User Message]\nplain worker task"));
    let worker_joined = worker_args.join("\n");
    assert!(!worker_joined.contains("Nara Project Manager"));
    assert!(!worker_joined.contains("Nara Home Orchestrator"));

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_5_switching_provider_resets_resume_token_emits_ws_and_runs_next_turn_on_new_provider()
 {
    let root = unique_temp_dir("reg5-switch");
    let proj_dir = root.join("repo");
    fs::create_dir_all(&proj_dir).expect("proj dir");
    let log_file = root.join("switch.log");
    let fake_cli = root.join("fake-switch.sh");
    write_recording_turn_cli(&fake_cli, &log_file);

    let srv = spawn_in_process_server(&root, Some(fake_cli)).await;
    let port = srv.port();
    let mut ws = connect_and_subscribe_ws(port, 0).await;
    let mut ws_events = Vec::new();

    let (_, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Switch Repo", "path": proj_dir.display().to_string() })),
    )
    .await;
    let project_id = proj_body["project"]["id"].as_str().expect("project id");

    let (cst, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "model": "claude-sonnet-4-6",
            "effort": "medium",
            "purpose": "provider switch regression"
        })),
    )
    .await;
    assert_eq!(cst, StatusCode::CREATED);
    let sid = created["sessionId"].as_str().expect("session id");

    let first_prompt = format!(
        "old opening {}middle-elided-segment{}\nkeep this context {{\"token\":\"synthetic-handoff-secret\"}}",
        "가".repeat(4_100),
        "가".repeat(4_100)
    );
    let (m1, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": first_prompt })),
    )
    .await;
    assert_eq!(m1, StatusCode::OK);
    wait_for_turn_completed(port, sid, 1).await;

    let (_, before_patch) =
        http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
    assert_eq!(before_patch["session"]["resumeToken"], "cli-resume-tok-1");

    let (pst, patched) = http_req(
        port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "high"
        })),
    )
    .await;
    assert_eq!(pst, StatusCode::OK);
    assert_eq!(patched["provider"], "codex");
    assert_eq!(patched["model"], "gpt-5.4");
    assert_eq!(patched["effort"], "high");
    assert_eq!(patched["resumeToken"], Value::Null);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("session.updated")
                && ev["sessionId"].as_str() == Some(sid)
                && ev["payload"]["session"]["provider"].as_str() == Some("codex")
                && ev["payload"]["session"]["model"].as_str() == Some("gpt-5.4")
                && ev["payload"]["session"]["effort"].as_str() == Some("high")
                && ev["payload"]["session"]["resumeToken"].is_null()
        })
    })
    .await;

    let (m2, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "turn two on codex" })),
    )
    .await;
    assert_eq!(m2, StatusCode::OK);
    wait_for_turn_completed(port, sid, 2).await;

    let (m3, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "turn three resumes" })),
    )
    .await;
    assert_eq!(m3, StatusCode::OK);
    wait_for_turn_completed(port, sid, 3).await;

    let turns = read_recorded_turns(&log_file);
    assert_eq!(turns.len(), 3);
    assert!(turns[0].1.iter().any(|a| a == "claude-sonnet-4-6"));
    assert_eq!(turns[1].1[0], "exec");
    assert_ne!(turns[1].1[1], "resume");
    assert!(
        turns[1]
            .1
            .windows(2)
            .any(|w| w[0] == "-m" && w[1] == "gpt-5.4")
    );
    assert!(
        turns[1]
            .1
            .windows(2)
            .any(|w| w[0] == "-c" && w[1] == "model_reasoning_effort=high")
    );
    let (prefix, current_prompt) = turns[1]
        .1
        .last()
        .unwrap()
        .split_once("\n\n[User Message]\n")
        .expect("switched provider receives handoff");
    assert!(prefix.starts_with("[Role & Workspace Context]\n[Response Style]\n"));
    let handoff_idx = prefix
        .find("[Previous Conversation Handoff]\n")
        .expect("switched provider receives previous conversation handoff section");
    let handoff = &prefix[handoff_idx..];
    let handoff_body = handoff
        .strip_prefix("[Previous Conversation Handoff]\n")
        .expect("handoff starts with header");
    let (user_handoff, assistant_handoff) = handoff_body
        .split_once("\nAssistant: ")
        .expect("handoff preserves both user and assistant messages");
    assert!(user_handoff.starts_with("User: old opening "));
    assert!(user_handoff.contains('…'));
    assert!(!user_handoff.contains("middle-elided-segment"));
    assert!(user_handoff.contains("keep this context"));
    assert!(user_handoff.contains("[REDACTED"));
    assert!(!user_handoff.contains("synthetic-handoff-secret"));
    assert!(user_handoff.chars().count() <= 2_000);
    assert!(assistant_handoff.contains("provider-ok"));
    assert!(handoff.chars().count() <= 8_000);
    assert_eq!(current_prompt, "turn two on codex");
    assert_eq!(&turns[2].1[..3], ["exec", "resume", "codex-resume-tok-1"]);
    let resumed_prompt = turns[2].1.last().unwrap();
    assert!(!resumed_prompt.contains("[Role & Workspace Context]"));
    assert!(!resumed_prompt.contains("[Auto-Loaded Stack Skills]"));
    let (resumed_host_context, resumed_user_text) = resumed_prompt
        .split_once("\n\n[User Message]\n")
        .expect("resumed turn separates host context from user text");
    assert!(resumed_host_context.starts_with("[Response Style]\n"));
    assert_eq!(resumed_user_text, "turn three resumes");

    let (_, after_resume) =
        http_req(port, Method::GET, &format!("/api/sessions/{sid}"), None).await;
    let before_items = before_patch["items"].as_array().unwrap();
    let after_items = after_resume["items"].as_array().unwrap();
    assert_eq!(&after_items[..before_items.len()], before_items);
    let saved_prompts: Vec<_> = after_items
        .iter()
        .filter_map(|record| record["item"]["input"]["text"].as_str())
        .collect();
    assert_eq!(
        saved_prompts,
        [
            first_prompt.as_str(),
            "turn two on codex",
            "turn three resumes"
        ]
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn rate_limit_broadcast_and_retry_through_sqlite_and_fake_cli() {
    let root = unique_temp_dir("limit-handoff-pipeline");
    let fake_cli = root.join("fake-turn.sh");
    write_executable(
        &fake_cli,
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
if [ "$1" != exec ]; then
  printf '%s\n' '{"is_error":true,"result":"usage limit reached","resetsAt":"2026-11-30T00:00:00Z"}'
  exit 1
fi
for prompt in "$@"; do :; done
[ "$2" != resume ] || exit 1
case "$prompt" in
  *synthetic-pipeline-secret*) exit 1 ;;
  *'[Previous Conversation Handoff]'*'retained question'*'Assistant: prior answer'*'[User Message]'*'continue now') ;;
  *) exit 1 ;;
esac
printf '%s\n' '{"type":"thread.started","thread_id":"new-native-token"}'
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"retried answer"}}'
"#,
    );
    let db = Arc::new(DeskDb::open_in_memory(Some(&migrations_dir())).unwrap());
    let state = Arc::new(Batch3State::default());
    *state.env.test_provider_bin.lock().unwrap() = Some(fake_cli);
    let realtime = Arc::new(Batch4State::default());
    let (session, _) = db
        .create_session(
            &json!({"provider":"claude", "role":"agent"}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap();
    let sid = session.id;
    let prior = db
        .append_session_turn_message(
            &sid,
            "message",
            &json!({
                "text": "retained question {\"token\":\"synthetic-pipeline-secret\"}"
            }),
            TurnOrigin::Host,
        )
        .unwrap();
    db.complete_session_turn(
        &sid,
        prior["threadId"].as_str().unwrap(),
        prior["turnId"].as_str().unwrap(),
        "prior answer",
        Some("old-native-token"),
        None,
    )
    .unwrap();
    let prior_items = serde_json::to_value(db.list_items(&sid).unwrap()).unwrap();
    let launch_turn = |text: &str| {
        let turn = db
            .append_session_turn_message(&sid, "message", &json!({"text":text}), TurnOrigin::Host)
            .unwrap();
        spawn_session_turn(SpawnTurnParams {
            db: db.clone(),
            state: state.session.clone(),
            realtime: realtime.clone(),
            data_dir: root.clone(),
            session: db.get_session(&sid).unwrap(),
            thread_id: turn["threadId"].as_str().unwrap().into(),
            turn_id: turn["turnId"].as_str().unwrap().into(),
            prompt: text.into(),
            attachments: Vec::new(),
            is_queued_recovery: false,
            turn_wake: None,
        });
    };
    sync_db_events_and_notify(&db, &realtime).await;
    let mut events = realtime.subscribe();
    launch_turn("continue now");
    let notice = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.unwrap();
            if event.event_type == "provider.limit_reached" {
                break event;
            }
        }
    })
    .await
    .expect("rate limit broadcast");
    assert_eq!(notice.session_id.as_deref(), Some(sid.as_str()));
    assert_eq!(notice.payload["resetsAt"], "2026-11-30T00:00:00Z");
    assert_eq!(notice.payload["lastPrompt"], "continue now");
    let events_after_failure = db.list_events_after(notice.seq - 1, 1).unwrap();
    assert_eq!(events_after_failure[0].payload, notice.payload);

    let (switched, _) = db
        .update_session(&sid, &json!({"provider":"codex"}))
        .unwrap();
    assert_eq!(switched.resume_token, None);
    launch_turn(notice.payload["lastPrompt"].as_str().unwrap());
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let event = events.recv().await.unwrap();
            assert_ne!(event.event_type, "agent.turn.failed", "{:?}", event.payload);
            if event.event_type == "agent.turn.completed" {
                break;
            }
        }
    })
    .await
    .expect("retried turn completion");
    let items = db.list_items(&sid).unwrap();
    assert_eq!(serde_json::to_value(&items[..2]).unwrap(), prior_items);
    assert_eq!(items.last().unwrap().item["text"], "retried answer");
    assert_eq!(
        db.get_session(&sid).unwrap().resume_token.as_deref(),
        Some("new-native-token")
    );
}

#[tokio::test]
async fn regression_6_archive_last_session_remove_project_reset_home_compositions_and_inbox_ws() {
    let root = unique_temp_dir("reg6-lifecycle");
    let proj_dir = root.join("proj-a");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let fake_af = proj_dir.join(".agent-flow/bin/af");
    write_executable(
        &fake_af,
        r#"#!/bin/sh
printf '%s\n' '{"ok":true,"digest":"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef","expanded":{"id":"custom-flow","version":1,"entry":"spec","nodes":[{"name":"spec","kind":"spec","phase":"spec_pending","scope":"run","collector":false,"params":{}},{"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"params":{"disposition":"pr"}}],"edges":[{"from":"spec","key":"baselined","to":"done","edgeClass":"forward","generated":false}]},"errors":[]}'
"#,
    );

    let srv = spawn_in_process_server(&root, None).await;
    let port = srv.port();
    let mut ws = connect_and_subscribe_ws(port, 0).await;
    let mut ws_events = Vec::new();

    let (pst, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Lifecycle Repo", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(pst, StatusCode::CREATED);
    let project_id = proj_body["project"]["id"].as_str().expect("project id");

    let (put_st, _) = http_req(
        port,
        Method::PUT,
        "/api/af/compositions/custom-flow",
        Some(json!({
            "project": project_id,
            "yaml": "id: custom-flow\nversion: 1\nkind: graph\nentry: spec\n"
        })),
    )
    .await;
    assert_eq!(put_st, StatusCode::OK);

    let (del_comp_st, _) = http_req(
        port,
        Method::DELETE,
        &format!("/api/af/compositions/custom-flow?project={project_id}"),
        None,
    )
    .await;
    assert_eq!(del_comp_st, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let saved = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("af.compositions.updated")
                && ev["payload"]["action"].as_str() == Some("saved")
                && ev["payload"]["projectId"].as_str() == Some(project_id)
                && ev["payload"]["compositionId"].as_str() == Some("custom-flow")
        });
        let deleted = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("af.compositions.updated")
                && ev["payload"]["action"].as_str() == Some("deleted")
                && ev["payload"]["projectId"].as_str() == Some(project_id)
                && ev["payload"]["compositionId"].as_str() == Some("custom-flow")
        });
        saved && deleted
    })
    .await;

    let (cst, sess_body) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "claude",
            "purpose": "only session"
        })),
    )
    .await;
    assert_eq!(cst, StatusCode::CREATED);
    let session_id = sess_body["sessionId"].as_str().expect("session id");

    let (ast, _) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{session_id}/archive"),
        None,
    )
    .await;
    assert_eq!(ast, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("session.archived")
                && ev["payload"]["sessionId"].as_str() == Some(session_id)
                && ev["payload"]["projectId"].as_str() == Some(project_id)
        })
    })
    .await;

    let (_, snap_after_archive) = http_req(port, Method::GET, "/api/snapshot", None).await;
    let active_in_project = snap_after_archive["sessions"]
        .as_array()
        .expect("sessions")
        .iter()
        .filter(|s| s["projectId"].as_str() == Some(project_id) && s["archivedAt"].is_null())
        .count();
    assert_eq!(active_in_project, 0);
    assert_eq!(snap_after_archive["archivedSessionCounts"][project_id], 1);

    let (dst, _) = http_req(
        port,
        Method::DELETE,
        &format!("/api/projects/{project_id}"),
        None,
    )
    .await;
    assert_eq!(dst, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let archived = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("project.archived")
                && ev["payload"]["projectId"].as_str() == Some(project_id)
        });
        let removed = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("project.removed")
                && ev["payload"]["projectId"].as_str() == Some(project_id)
        });
        archived && removed
    })
    .await;

    let (_, snap_after_remove) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert!(
        !snap_after_remove["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .any(|p| p["id"].as_str() == Some(project_id))
    );

    let (oget, orch1) = http_req(port, Method::GET, "/api/orchestration/orchestrator", None).await;
    assert_eq!(oget, StatusCode::OK);
    let first_orch_id = orch1["session"]["id"].as_str().expect("first orch id");

    let (ofresh, orch2) = http_req(
        port,
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(json!({})),
    )
    .await;
    assert_eq!(ofresh, StatusCode::OK);
    let second_orch_id = orch2["session"]["id"].as_str().expect("second orch id");
    assert_ne!(first_orch_id, second_orch_id);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let old_archived = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("session.archived")
                && ev["payload"]["sessionId"].as_str() == Some(first_orch_id)
        });
        let new_created = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("session.created")
                && ev["payload"]["session"]["id"].as_str() == Some(second_orch_id)
        });
        old_archived && new_created
    })
    .await;

    let (_, snap_after_home) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(
        snap_after_home["roleSessions"]["orchestrator"],
        second_orch_id
    );

    let db = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
        .expect("open test db");
    let inbox_id = "inbox-reg-1";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, project_id, session_id, created_at, updated_at) \
             VALUES (?1, 'approval', 'open', 'normal', 1, 'Approve deploy', 'Review needed', NULL, ?2, '2026-11-29T00:00:00Z', '2026-11-29T00:00:00Z')",
            [inbox_id, second_orch_id],
        )?;
        conn.execute(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, session_id, created_at, updated_at) VALUES ('inbox-reg-2', 'run_failed', 'open', 'normal', 1, 'Earlier session', ?1, '2026-11-30T00:00:00Z', '2026-11-30T00:00:00Z')",
            [first_orch_id],
        )?;
        Ok(())
    })
    .expect("seed inbox item");

    let (st, scoped) = http_req(
        port,
        Method::GET,
        &format!("/api/inbox?status=open&sessionId={second_orch_id}&limit=1"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(scoped[0]["id"], inbox_id);
    let (st, invalid) = http_req(
        port,
        Method::POST,
        "/api/inbox/inbox-reg-2/resolve",
        Some(json!({ "status": "open" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["error"]["code"], "invalid_input");
    let (st, unchanged) = http_req(port, Method::GET, "/api/inbox/inbox-reg-2", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(unchanged["status"], "open");
    let (st, dismissed) = http_req(
        port,
        Method::POST,
        "/api/inbox/inbox-reg-2/resolve",
        Some(json!({ "status": "dismissed" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(dismissed["status"], "dismissed");
    let (st, stored) = http_req(
        port,
        Method::GET,
        &format!("/api/inbox?status=dismissed&sessionId={first_orch_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(stored[0]["id"], "inbox-reg-2");

    let (ist, resolved_item) = http_req(
        port,
        Method::POST,
        &format!("/api/inbox/{inbox_id}/resolve"),
        Some(json!({ "decision": "approved" })),
    )
    .await;
    assert_eq!(ist, StatusCode::OK);
    assert_eq!(resolved_item["status"], "resolved");

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("inbox.updated")
                && ev["payload"]["id"].as_str() == Some(inbox_id)
                && ev["payload"]["status"].as_str() == Some("resolved")
                && ev["payload"]["item"]["id"].as_str() == Some(inbox_id)
                && ev["payload"]["item"]["status"].as_str() == Some("resolved")
        })
    })
    .await;

    let (toggle_st, _) = http_req(
        port,
        Method::PATCH,
        "/api/providers/codex",
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(toggle_st, StatusCode::OK);

    let (acc_st, acc_body) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "agy",
            "label": "Work AGY",
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir"
        })),
    )
    .await;
    assert_eq!(acc_st, StatusCode::CREATED);
    let acc_id = acc_body["id"].as_str().expect("account id");

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let toggled = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("providers.updated")
                && ev["payload"]["provider"].as_str() == Some("codex")
                && ev["payload"]["reason"].as_str() == Some("provider_toggled")
        });
        let account_changed = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("providers.updated")
                && ev["payload"]["provider"].as_str() == Some("agy")
                && ev["payload"]["accountId"].as_str() == Some(acc_id)
                && ev["payload"]["reason"].as_str() == Some("account_changed")
        });
        toggled && account_changed
    })
    .await;

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_7_schedule_calendar_routine_crud_estop_and_scheduler_tick_emit_ws_schedule_updated()
 {
    let root = unique_temp_dir("reg7-schedule");
    let srv = spawn_in_process_server(&root, None).await;
    let port = srv.port();
    let mut ws = connect_and_subscribe_ws(port, 0).await;
    let mut ws_events = Vec::new();

    let (bst, bot_body) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "displayName": "Ops Bot",
            "role": "Operations monitor",
            "kind": "primary"
        })),
    )
    .await;
    assert_eq!(bst, StatusCode::CREATED);
    let bot_id = bot_body["bot"]["botId"].as_str().expect("bot id");

    let (rst, routine_body) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{bot_id}/routines"),
        Some(json!({
            "routineId": "morning-brief",
            "title": "Morning Brief",
            "scheduleMode": "daily",
            "timeOfDay": "09:30",
            "timezone": "Asia/Seoul",
            "paused": false,
            "promptMd": "Summarize overnight metrics"
        })),
    )
    .await;
    assert_eq!(rst, StatusCode::CREATED);
    let routine_id = routine_body["routineId"].as_str().expect("routine id");

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("routine_created")
                && ev["payload"]["routineId"].as_str() == Some(routine_id)
        })
    })
    .await;

    let now = now_millis();
    let cal_url = format!(
        "/api/schedules/calendar?startMs={}&endMs={}&tzOffsetMinutes=540&upcomingLimit=20",
        now - 3_600_000,
        now + 3 * 86_400_000
    );
    let (cst1, cal1) = http_req(port, Method::GET, &cal_url, None).await;
    assert_eq!(cst1, StatusCode::OK);
    assert!(
        cal1["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .any(|r| r["routineId"].as_str() == Some(routine_id) && r["paused"] == false)
    );
    assert!(
        !cal1["occurrences"]
            .as_array()
            .expect("occurrences")
            .is_empty(),
        "expected projected daily occurrences"
    );
    assert!(
        cal1["upcoming"]
            .as_array()
            .expect("upcoming")
            .iter()
            .any(|u| u["routineId"].as_str() == Some(routine_id))
    );

    let (pst_pause, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/bots/{bot_id}/routines/{routine_id}"),
        Some(json!({ "paused": true })),
    )
    .await;
    assert_eq!(pst_pause, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("routine_updated")
                && ev["payload"]["routineId"].as_str() == Some(routine_id)
                && ev["payload"]["paused"] == true
        })
    })
    .await;

    let (_, cal_paused) = http_req(port, Method::GET, &cal_url, None).await;
    assert!(
        !cal_paused["upcoming"]
            .as_array()
            .expect("upcoming")
            .iter()
            .any(|u| u["routineId"].as_str() == Some(routine_id))
    );

    let (pst_resume, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/bots/{bot_id}/routines/{routine_id}"),
        Some(json!({ "paused": false })),
    )
    .await;
    assert_eq!(pst_resume, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("routine_updated")
                && ev["payload"]["routineId"].as_str() == Some(routine_id)
                && ev["payload"]["paused"] == false
        })
    })
    .await;

    let (run_st, run_body) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/{bot_id}/routines/{routine_id}/run"),
        None,
    )
    .await;
    assert_eq!(run_st, StatusCode::CREATED);
    let run_id = run_body["runId"].as_str().expect("run id");

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("routine_run_started")
                && ev["payload"]["runId"].as_str() == Some(run_id)
        })
    })
    .await;

    let (_, cal_running) = http_req(port, Method::GET, &cal_url, None).await;
    assert!(
        cal_running["upcoming"]
            .as_array()
            .expect("upcoming")
            .iter()
            .any(|u| u["routineId"].as_str() == Some(routine_id) && u["status"] == "running")
    );

    let (est_on, _) = http_req(
        port,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": true })),
    )
    .await;
    assert_eq!(est_on, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        let estop_ev = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("bots.estop.updated") && ev["payload"]["estop"] == true
        });
        let sched_ev = evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("estop")
                && ev["payload"]["estop"] == true
        });
        estop_ev && sched_ev
    })
    .await;

    let (est_off, _) = http_req(
        port,
        Method::POST,
        "/api/bots/estop",
        Some(json!({ "active": false })),
    )
    .await;
    assert_eq!(est_off, StatusCode::OK);

    let (del_st, _) = http_req(
        port,
        Method::DELETE,
        &format!("/api/bots/{bot_id}/routines/{routine_id}"),
        None,
    )
    .await;
    assert_eq!(del_st, StatusCode::OK);

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("schedule.updated")
                && ev["payload"]["action"].as_str() == Some("routine_deleted")
                && ev["payload"]["routineId"].as_str() == Some(routine_id)
        })
    })
    .await;

    let (_, cal_deleted) = http_req(port, Method::GET, &cal_url, None).await;
    assert!(
        !cal_deleted["routines"]
            .as_array()
            .expect("routines")
            .iter()
            .any(|r| r["routineId"].as_str() == Some(routine_id))
    );

    let tick_db = Arc::new(
        DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
            .expect("open tick db"),
    );
    let tick_realtime = Arc::new(Batch4State::default());
    let mut rt_rx = tick_realtime.subscribe();
    let tick_bot = tick_db
        .create_bot(
            &json!({ "displayName": "Tick Bot", "role": "Scheduler", "kind": "specialist" }),
        )
        .expect("create tick bot");
    let tick_bot_id = tick_bot["botId"].as_str().expect("tick bot id");
    let tick_routine = tick_db
        .create_bot_routine(
            tick_bot_id,
            &json!({
                "routineId": "every-15m",
                "title": "Every 15m",
                "scheduleMode": "interval",
                "intervalMinutes": 15,
                "paused": false
            }),
        )
        .expect("create interval routine");
    let tick_routine_id = tick_routine["routineId"].as_str().expect("tick routine id");
    sync_db_events_and_notify(&tick_db, &tick_realtime).await;
    while rt_rx.try_recv().is_ok() {}

    let base_slot_ms = 1_764_403_200_000i64;
    let mut sched_state = RoutineSchedulerState::new(base_slot_ms - 60_000);
    let started = run_scheduler_tick_sync(&tick_db, &mut sched_state, base_slot_ms + 10_000)
        .expect("run scheduler tick");
    assert_eq!(started, 1);
    sync_db_events_and_notify(&tick_db, &tick_realtime).await;

    let mut tick_events = Vec::new();
    while let Ok(ev) = rt_rx.try_recv() {
        tick_events.push(ev);
    }
    assert!(
        tick_events.iter().any(|ev| {
            ev.event_type == "schedule.updated"
                && ev.payload["action"].as_str() == Some("routine_run_started")
                && ev.payload["routineId"].as_str() == Some(tick_routine_id)
        }),
        "scheduler tick must emit schedule.updated; got: {tick_events:?}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn regression_8_custom_af_workflow_multi_provider_step_routing_and_claude_weekly_limit() {
    let root = unique_temp_dir("reg8-workflow-routing");
    let proj_dir = root.join("multi-provider-repo");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let fake_af = proj_dir.join(".agent-flow/bin/af");
    write_executable(
        &fake_af,
        r#"#!/bin/sh
printf '%s\n' '{"ok":true,"digest":"abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789","expanded":{"id":"custom-multi-provider","version":1,"entry":"plan","nodes":[{"name":"plan","kind":"plan","phase":"planned","scope":"run","collector":true,"params":{}},{"name":"work","kind":"agent_step","phase":"executing","scope":"run","collector":true,"params":{}},{"name":"review","kind":"review","phase":"verifying","scope":"run","collector":false,"params":{}},{"name":"spec_check","kind":"spec_check","phase":"verifying","scope":"run","collector":false,"params":{}},{"name":"done","kind":"done","phase":null,"scope":"run","collector":false,"params":{"disposition":"pr"}}],"edges":[{"from":"plan","key":"validated","to":"work","edgeClass":"forward","generated":false},{"from":"work","key":"exited","to":"review","edgeClass":"forward","generated":false},{"from":"review","key":"approve","to":"spec_check","edgeClass":"forward","generated":false},{"from":"spec_check","key":"met","to":"done","edgeClass":"forward","generated":false}]},"errors":[]}'
"#,
    );

    let fake_cli = root.join("fake-limit-cli.sh");
    write_executable(
        &fake_cli,
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
if [ "$1" = "exec" ]; then
  for prompt in "$@"; do :; done
  case "$prompt" in
    *'[Previous Conversation Handoff]'*'Assistant: earlier answer'*'[User Message]'*'trigger weekly limit codex') ;;
    *) printf '%s\n' 'missing context or retry prompt' >&2; exit 1 ;;
  esac
  printf '%s\n' '{"type":"thread.started","thread_id":"codex-wf-1"}'
  printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"codex-step-ok"}}'
  exit 0
fi
IS_CLAUDE=0
for arg in "$@"; do
  if [ "$arg" = "opus" ] || [ "$arg" = "--append-system-prompt" ]; then
    IS_CLAUDE=1
  fi
done
if [ "$IS_CLAUDE" -eq 1 ]; then
  last_line=$(printf '%s\n' "$2" | tail -n 1)
  if [ "$last_line" = "earlier question" ]; then
    printf '%s\n' '{"result":"earlier answer","session_id":"previous-native-session"}'
    exit 0
  fi
  printf '%s\n' '{"is_error":true,"result":"You'\''ve hit your weekly limit · resets Monday 00:00 UTC"}'
  if [ "$last_line" = "trigger weekly limit codex" ]; then
    exit 0
  fi
  exit 1
fi
if [ "$1" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1}}"
        ;;
      *'"method":"session/new"'*)
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"agy-wf-1\"}}"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}"
        ;;
      *'"method":"session/prompt"'*)
        case "$line" in
          *'[Previous Conversation Handoff]'*'Assistant: earlier answer'*'[User Message]'*'trigger weekly limit agy'*)
            printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"agy-wf-1","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"agy-step-ok"}}}}'
            printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\"}}"
            ;;
          *)
            printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"error\":{\"code\":-32000,\"message\":\"missing context or retry prompt\"}}"
            ;;
        esac
        ;;
      *'"method":"session/close"'*)
        printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}"
        exit 0
        ;;
    esac
  done
  exit 0
fi
printf '%s\n' 'unexpected non-acp fallback invocation' >&2
exit 64
"#,
    );

    let srv = spawn_in_process_server(&root, Some(fake_cli)).await;
    let port = srv.port();
    let mut ws = connect_and_subscribe_ws(port, 0).await;
    let mut ws_events = Vec::new();

    let (pst, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Multi Provider Repo", "path": proj_dir.display().to_string() })),
    )
    .await;
    assert_eq!(pst, StatusCode::CREATED);
    let project_id = proj_body["project"]["id"].as_str().expect("project id");

    let custom_yaml = concat!(
        "id: custom-multi-provider\n",
        "version: 1\n",
        "kind: graph\n",
        "entry: plan\n",
        "nodes:\n",
        "  plan: {kind: plan}\n",
        "  work: {kind: agent_step}\n",
        "  review: {kind: review}\n",
        "  spec_check: {kind: spec_check}\n",
        "  done: {kind: done, disposition: pr}\n",
    );
    let (put_st, put_body) = http_req(
        port,
        Method::PUT,
        "/api/af/compositions/custom-multi-provider",
        Some(json!({
            "project": project_id,
            "yaml": custom_yaml
        })),
    )
    .await;
    assert_eq!(put_st, StatusCode::OK);
    assert_eq!(put_body["id"], "custom-multi-provider");

    wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(5), |evs| {
        evs.iter().any(|ev| {
            ev["type"].as_str() == Some("af.compositions.updated")
                && ev["payload"]["action"].as_str() == Some("saved")
                && ev["payload"]["projectId"].as_str() == Some(project_id)
                && ev["payload"]["compositionId"].as_str() == Some("custom-multi-provider")
        })
    })
    .await;

    let (get_st, get_body) = http_req(
        port,
        Method::GET,
        &format!("/api/af/compositions/custom-multi-provider?project={project_id}"),
        None,
    )
    .await;
    assert_eq!(get_st, StatusCode::OK);
    assert_eq!(get_body["item"]["id"], "custom-multi-provider");
    assert_eq!(get_body["item"]["valid"], true);

    let (set_st, settings_body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "af": {
                "workflowDefaults": {
                    "custom-multi-provider": {
                        "provider": "codex",
                        "model": "gpt-6.2-astra",
                        "effort": "low",
                        "steps": {
                            "plan": {
                                "provider": "agy",
                                "model": "gemini-4-neon-high",
                                "effort": "medium"
                            },
                            "work": {
                                "provider": "codex",
                                "model": "gpt-6.2-astra",
                                "effort": "medium"
                            },
                            "review": {
                                "provider": "claude",
                                "model": "opus",
                                "effort": "high"
                            }
                        }
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(set_st, StatusCode::OK);

    let (res_st, resolved) = http_req(
        port,
        Method::POST,
        "/api/af/compositions/resolve-models",
        Some(json!({
            "flowKey": ".agent-flow/compositions/custom-multi-provider.yaml",
            "stepIds": ["plan", "work", "review", "spec_check"],
            "fallbackProvider": "claude"
        })),
    )
    .await;
    assert_eq!(res_st, StatusCode::OK);
    assert_eq!(resolved["steps"]["plan"]["provider"], "agy");
    assert_eq!(resolved["steps"]["plan"]["model"], "gemini-4-neon-high");
    assert_eq!(resolved["steps"]["plan"]["inherited"], false);

    assert_eq!(resolved["steps"]["work"]["provider"], "codex");
    assert_eq!(resolved["steps"]["work"]["model"], "gpt-6.2-astra");
    assert_eq!(resolved["steps"]["work"]["effort"], "medium");
    assert_eq!(resolved["steps"]["work"]["inherited"], false);

    assert_eq!(resolved["steps"]["review"]["provider"], "claude");
    assert_eq!(resolved["steps"]["review"]["model"], "opus");
    assert_eq!(resolved["steps"]["review"]["effort"], "high");
    assert_eq!(resolved["steps"]["review"]["inherited"], false);

    assert_eq!(resolved["steps"]["spec_check"]["provider"], "codex");
    assert_eq!(resolved["steps"]["spec_check"]["model"], "gpt-6.2-astra");
    assert_eq!(resolved["steps"]["spec_check"]["effort"], "low");
    assert_eq!(resolved["steps"]["spec_check"]["inherited"], true);

    let (plan_model, plan_inv) = resolve_workflow_step_invocation(
        &settings_body,
        "custom-multi-provider",
        "plan",
        Some("claude"),
        "Draft plan",
        None,
        None,
    );
    assert_eq!(plan_model.provider, "agy");
    let mut expected_plan_args = af_desk_server::agy_acp::AGY_ACP_ARGS.to_vec();
    expected_plan_args.push("--sandbox");
    assert_eq!(plan_inv.args, expected_plan_args);
    assert!(
        !plan_inv
            .args
            .iter()
            .any(|a| a == "-p" || a == "--print" || a == "--effort")
    );
    let plan_acp = plan_inv.acp_turn.expect("agy workflow step runs over ACP");
    assert_eq!(plan_acp.prompt, "Draft plan");
    assert_eq!(plan_acp.model.as_deref(), Some("gemini-4-neon-high"));
    assert_eq!(plan_acp.effort.as_deref(), Some("medium"));

    let (work_model, work_inv) = resolve_workflow_step_invocation(
        &settings_body,
        "custom-multi-provider",
        "work",
        Some("claude"),
        "Implement slice",
        None,
        None,
    );
    assert_eq!(work_model.provider, "codex");
    assert!(work_inv.args.iter().any(|a| a == "--skip-git-repo-check"));
    assert!(
        work_inv
            .args
            .windows(2)
            .any(|w| w[0] == "-m" && w[1] == "gpt-6.2-astra")
    );
    assert!(
        work_inv
            .args
            .windows(2)
            .any(|w| w[0] == "-c" && w[1] == "model_reasoning_effort=medium")
    );

    let (review_model, review_inv) = resolve_workflow_step_invocation(
        &settings_body,
        "custom-multi-provider",
        "review",
        Some("claude"),
        "Review diff",
        None,
        None,
    );
    assert_eq!(review_model.provider, "claude");
    assert!(
        review_inv
            .args
            .windows(2)
            .any(|w| w[0] == "--model" && w[1] == "opus")
    );
    assert!(
        review_inv
            .args
            .windows(2)
            .any(|w| w[0] == "--effort" && w[1] == "high")
    );

    let (spec_model, spec_inv) = resolve_workflow_step_invocation(
        &settings_body,
        "custom-multi-provider",
        "spec_check",
        Some("claude"),
        "Verify spec",
        None,
        None,
    );
    assert_eq!(spec_model.provider, "codex");
    assert!(spec_model.inherited);
    assert!(spec_inv.args.iter().any(|a| a == "--skip-git-repo-check"));

    let (err_code, err_msg) = extract_cli_error(
        "claude",
        r#"{"is_error":true,"result":"You've hit your weekly limit · resets Monday 00:00 UTC"}"#,
        "",
        Some(1),
    );
    assert_eq!(err_code, "usage_limit_reached");
    assert!(err_msg.contains("사용 한도"));

    for (prov, model) in [("agy", "gemini-4-neon-high"), ("codex", "gpt-6.2-astra")] {
        let (created_status, sess) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "claude",
                "model": "opus",
                "effort": "high",
                "purpose": format!("continue on {prov} after rate limit")
            })),
        )
        .await;
        assert_eq!(created_status, StatusCode::CREATED);
        let sid = sess["sessionId"].as_str().expect("sid");
        let session_path = format!("/api/sessions/{sid}");
        let messages_path = format!("{session_path}/messages");
        let (message_status, _) = http_req(
            port,
            Method::POST,
            &messages_path,
            Some(json!({ "text": "earlier question" })),
        )
        .await;
        assert_eq!(message_status, StatusCode::OK);
        wait_for_turn_completed(port, sid, 1).await;

        let retry_prompt = format!("trigger weekly limit {prov}");
        let (limited_status, _) = http_req(
            port,
            Method::POST,
            &messages_path,
            Some(json!({ "text": retry_prompt })),
        )
        .await;
        assert_eq!(limited_status, StatusCode::OK);
        wait_for_ws_events(&mut ws, &mut ws_events, Duration::from_secs(10), |events| {
            events
                .iter()
                .any(|event| event["type"] == "provider.limit_reached" && event["sessionId"] == sid)
        })
        .await;
        let failure = ws_events
            .iter()
            .find(|event| event["type"] == "agent.turn.failed" && event["sessionId"] == sid)
            .expect("turn failure event");
        assert_eq!(failure["payload"]["error"]["code"], "usage_limit_reached");
        let limit = ws_events
            .iter()
            .find(|event| event["type"] == "provider.limit_reached" && event["sessionId"] == sid)
            .expect("provider limit event");
        assert!(failure["seq"].as_i64().unwrap() < limit["seq"].as_i64().unwrap());
        let payload = &limit["payload"];
        assert_eq!(payload["sessionId"], sid);
        assert_eq!(payload["projectId"], project_id);
        assert_eq!(payload["provider"], "claude");
        assert_eq!(payload["model"], "opus");
        assert_eq!(payload["role"], "agent");
        assert_eq!(payload["resetsAt"], "Monday 00:00 UTC");
        assert_eq!(payload["lastPrompt"], retry_prompt);
        assert!(
            payload["message"]
                .as_str()
                .unwrap()
                .contains("weekly limit")
        );

        let (patch_status, patched) = http_req(
            port,
            Method::PATCH,
            &session_path,
            Some(json!({ "provider": prov, "model": model })),
        )
        .await;
        assert_eq!(patch_status, StatusCode::OK);
        assert_eq!(patched["provider"], prov);
        assert_eq!(patched["resumeToken"], Value::Null);

        let (retry_status, _) = http_req(
            port,
            Method::POST,
            &messages_path,
            Some(json!({ "text": payload["lastPrompt"] })),
        )
        .await;
        assert_eq!(retry_status, StatusCode::OK);
        wait_for_turn_completed(port, sid, 2).await;
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn codex_quota_probe_reads_only_account_metadata_and_preserves_profile_identity() {
    let root = unique_temp_dir("codex-quota");
    let script = root.join("bin/codex");
    write_executable(
        &script,
        r#"#!/bin/sh
set -eu
[ "$1" = app-server ]
case "$CODEX_HOME" in */team-a) pct=31 ;; */team-b) pct=87 ;; *) exit 1 ;; esac
[ -z "${OPENAI_API_KEY:-}" ]
while IFS= read -r msg; do
  case "$msg" in
    *'"method":"initialize"'*) printf '{"id":1,"result":{"codexHome":"%s"}}\n' "$CODEX_HOME";;
    *'"method":"initialized"'*) ;;
    *'"method":"account/read"'*'"refreshToken":false'*) echo '{"id":42,"result":{"account":{"type":"chatgpt","planType":"plus"}}}';;
    *'"method":"account/rateLimits/read"'*) printf '{"id":43,"result":{"ordinaryUsageAllowed":false,"rateLimits":{"limitId":"codex","primary":{"usedPercent":100,"windowDurationMins":300},"secondary":{"usedPercent":%s,"windowDurationMins":10080,"resetsAt":4102444800}}}}\n' "$pct";;
    *) exit 2;;
  esac
done
"#,
    );
    let srv = spawn_server_subprocess(
        &root,
        &[
            ("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1".into()),
            (
                "AFDESK_TEST_DISCOVERY_BIN_CODEX",
                script.display().to_string(),
            ),
            ("OPENAI_API_KEY", "test-must-not-inherit".into()),
        ],
    )
    .await;
    for (id, provider) in [
        ("team-a", "codex"),
        ("team-b", "codex"),
        ("team-c", "claude"),
    ] {
        let (code, _) = http_req(
            srv.port(),
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id, "label": id, "providerKind": provider, "authMode":"subscription_cli",
                "profileIsolation":"isolated_dir","profileDir":format!("profiles/{id}")
            })),
        )
        .await;
        assert_eq!(code, StatusCode::CREATED);
    }
    let (_, before) = http_req(srv.port(), Method::GET, "/api/usage/limits", None).await;
    assert_eq!(before["windows"], json!([]));
    let (status, response) = http_req(
        srv.port(),
        Method::POST,
        "/api/provider-accounts/probe-all",
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(response["results"].as_array().unwrap().len(), 2);
    assert!(
        response["results"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["ok"] == true)
    );
    let (_, limits) = http_req(srv.port(), Method::GET, "/api/usage/limits", None).await;
    let windows = limits["windows"].as_array().unwrap();
    assert_eq!(windows.len(), 6);
    for (id, pct) in [("team-a", 31.0), ("team-b", 87.0)] {
        let record = |period: &str| {
            windows
                .iter()
                .find(|w| w["accountId"] == id && w["windowId"] == period)
                .unwrap()
        };
        assert_eq!(record("weekly")["usedPercent"].as_f64(), Some(pct));
        assert!(
            record("weekly")["resetsAt"]
                .as_str()
                .unwrap()
                .starts_with("2100-01-01")
        );
        assert_eq!(record("5h")["status"], "limited");
        assert_eq!(record("account")["status"], "restricted");
    }
    write_executable(&script, "#!/bin/sh\nexit 1\n");
    let (_, failed) = http_req(
        srv.port(),
        Method::POST,
        "/api/provider-accounts/team-a/probe",
        Some(json!({ "refresh": "manual" })),
    )
    .await;
    assert_eq!(failed["ok"], false);
    let (_, limits) = http_req(srv.port(), Method::GET, "/api/usage/limits", None).await;
    assert!(
        limits["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["accountId"] == "team-a"
                && w["windowId"] == "weekly"
                && w["status"] == "stale"),
        "probe={failed} limits={limits}"
    );
    drop(srv);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn regression_9_settings_provider_accounts_and_mcp_marketplace_wire_contracts() {
    let root = unique_temp_dir("reg9-settings-contracts");
    let srv = spawn_in_process_server(&root, None).await;
    let port = srv.port();

    let (lst0, list0) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(lst0, StatusCode::OK);
    let host_kind = list0["hostKind"]
        .as_str()
        .expect("GET /api/provider-accounts must include hostKind");
    assert!(
        matches!(host_kind, "local_mac" | "local_other" | "cloud_vm"),
        "unexpected hostKind: {host_kind}"
    );
    assert_eq!(list0["isBOff"], false);
    assert!(list0["accounts"].is_array());

    let (cst, created) = http_req(
        port,
        Method::POST,
        "/api/provider-accounts",
        Some(json!({
            "providerKind": "claude",
            "label": "Claude Primary",
            "authMode": "subscription_cli",
            "profileIsolation": "host_default",
            "enabled": true
        })),
    )
    .await;
    assert_eq!(cst, StatusCode::CREATED);
    let acc_id = created["account"]["id"]
        .as_str()
        .expect("POST /api/provider-accounts must return account.id");
    assert_eq!(created["status"]["accountId"], acc_id);
    assert_eq!(created["status"]["authState"], "ready");
    assert_eq!(created["status"]["hostCompatibility"], "local_and_cloud");
    assert!(created["status"]["quotaSnapshot"]["windows"].is_array());
    assert!(created["status"]["quotaSnapshot"]["status"].is_string());

    let (lst1, list1) = http_req(port, Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(lst1, StatusCode::OK);
    assert_eq!(list1["hostKind"], host_kind);
    let accounts = list1["accounts"].as_array().expect("accounts array");
    assert_eq!(accounts.len(), 1);
    assert_eq!(accounts[0]["account"]["id"], acc_id);
    assert_eq!(accounts[0]["status"]["accountId"], acc_id);

    let (pst, probed_all) =
        http_req(port, Method::POST, "/api/provider-accounts/probe-all", None).await;
    assert_eq!(pst, StatusCode::OK);
    assert_eq!(probed_all["hostKind"], host_kind);
    assert_eq!(probed_all["isBOff"], false);
    let probed_accounts = probed_all["accounts"]
        .as_array()
        .expect("probe-all must return accounts array");
    assert_eq!(probed_accounts.len(), 1);
    assert_eq!(probed_accounts[0]["account"]["id"], acc_id);
    assert_eq!(probed_accounts[0]["status"]["accountId"], acc_id);

    let (p1st, probed_one) = http_req(
        port,
        Method::POST,
        &format!("/api/provider-accounts/{acc_id}/probe"),
        None,
    )
    .await;
    assert_eq!(p1st, StatusCode::OK);
    assert_eq!(probed_one["account"]["id"], acc_id);
    assert_eq!(probed_one["status"]["accountId"], acc_id);

    let (patch_st, patched) = http_req(
        port,
        Method::PATCH,
        &format!("/api/provider-accounts/{acc_id}"),
        Some(json!({ "label": "Claude Updated" })),
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK);
    assert_eq!(patched["account"]["label"], "Claude Updated");
    assert_eq!(patched["status"]["accountId"], acc_id);

    let (cat_st, catalog) = http_req(port, Method::GET, "/api/mcp-marketplace/catalog", None).await;
    assert_eq!(cat_st, StatusCode::OK);
    assert_eq!(catalog["source"], "builtin");
    let mcp_host_kind = catalog["currentHostKind"]
        .as_str()
        .expect("catalog must include currentHostKind");
    assert!(
        matches!(mcp_host_kind, "local_mac" | "cloud_vm"),
        "unexpected currentHostKind: {mcp_host_kind}"
    );
    assert!(catalog.get("remoteUpdatedAt").is_some());
    let entries = catalog["entries"]
        .as_array()
        .expect("catalog must include entries array");
    assert!(
        entries.len() >= 4,
        "curated catalog should expose verified MCP servers"
    );
    for entry in entries {
        assert!(entry["id"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(entry["name"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(entry["titleKo"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(entry["summaryKo"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(entry["publisher"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(entry["trustTier"].is_string());
        assert!(entry["category"].is_string());
        assert!(entry["transport"].is_string());
        assert!(entry["hostCompat"].is_string());
        assert!(entry["riskTier"].is_string());
        assert!(entry["defaultActionClasses"].is_array());
        assert!(entry["requiredSecrets"].is_array());
        assert!(entry["configFields"].is_array());
        assert!(entry["expectedToolsPreview"].is_array());
        assert!(entry["tags"].is_array());
    }

    let (inst0_st, installs0) =
        http_req(port, Method::GET, "/api/mcp-marketplace/installs", None).await;
    assert_eq!(inst0_st, StatusCode::OK);
    assert_eq!(installs0["installs"], json!([]));

    let (ins_st, installed) = http_req(
        port,
        Method::POST,
        "/api/mcp-marketplace/install",
        Some(json!({
            "installId": "filesystem",
            "catalogId": "filesystem",
            "name": "filesystem",
            "titleKo": "파일시스템",
            "publisher": "Model Context Protocol",
            "trustTier": "verified_official",
            "category": "dev_code",
            "transport": "stdio",
            "riskTier": "read_only",
            "pinnedVersion": "2025.3.28",
            "enabled": true,
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": "npx",
                "args": ["-y", "@modelcontextprotocol/server-filesystem@2025.3.28", "/tmp"]
            },
            "targetProviders": ["claude", "codex", "agy"],
            "targetBotIds": []
        })),
    )
    .await;
    assert_eq!(ins_st, StatusCode::CREATED);
    assert_eq!(installed["install"]["installId"], "filesystem");
    assert!(installed["install"]["vaultRefs"].is_object());
    assert_eq!(installed["install"]["specWithoutSecrets"]["type"], "stdio");

    let (inst1_st, installs1) =
        http_req(port, Method::GET, "/api/mcp-marketplace/installs", None).await;
    assert_eq!(inst1_st, StatusCode::OK);
    let inst_arr = installs1["installs"].as_array().expect("installs array");
    assert_eq!(inst_arr.len(), 1);
    assert_eq!(inst_arr[0]["installId"], "filesystem");
    assert!(inst_arr[0]["vaultRefs"].is_object());
    assert_eq!(inst_arr[0]["specWithoutSecrets"]["type"], "stdio");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
