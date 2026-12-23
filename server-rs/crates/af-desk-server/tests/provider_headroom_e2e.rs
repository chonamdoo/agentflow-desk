#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_protocol::NewTaskHeadroom;
use chrono::{TimeDelta, Utc};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "provider-headroom-e2e-token-0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempRoot(PathBuf);

impl TempRoot {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-desk-headroom-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(dir.join("data")).expect("data dir");
        fs::create_dir_all(dir.join("lock")).expect("lock dir");
        fs::create_dir_all(dir.join("repo/.git")).expect("repo git dir");
        Self(dir)
    }

    fn data_dir(&self) -> PathBuf {
        self.0.join("data")
    }

    fn lock_dir(&self) -> PathBuf {
        self.0.join("lock")
    }

    fn repo_dir(&self) -> PathBuf {
        self.0.join("repo")
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempRoot {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn test_config(root: &TempRoot) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.0.0-test".to_string(),
        data_dir: Some(root.data_dir()),
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        web_dir: None,
        lock_home: root.lock_dir(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        instance_id: "inst-headroom-test".to_string(),
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    bearer: &str,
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
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let mut builder = hyper::Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"));
    if !payload.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status();
    let bytes = res
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, val)
}

fn ts_offset(secs: i64) -> String {
    (Utc::now() + TimeDelta::seconds(secs)).to_rfc3339_opts(chrono::SecondsFormat::Secs, true)
}

fn write_fake_cli(path: &Path, script: &str) {
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

fn verified_probe(
    subject: &str,
    auth_gen: i64,
    auth_state: &str,
    verification_state: &str,
) -> Value {
    json!({
        "authState": auth_state,
        "verificationState": verification_state,
        "isolationStatus": "isolated_verified",
        "identitySource": "cli_status",
        "identitySubject": subject,
        "boundSubject": subject,
        "authGeneration": auth_gen,
        "lastCheckedAt": ts_offset(-10),
        "loginExpiresAt": ts_offset(3600)
    })
}

fn write_probes(data_dir: &Path, map: BTreeMap<String, Value>) {
    fs::write(
        data_dir.join("provider-account-probes.json"),
        serde_json::to_string_pretty(&map).expect("encode probes"),
    )
    .expect("write probes");
}

fn sql_str(s: &str) -> String {
    format!("'{}'", s.replace('\'', "''"))
}

fn seed_account(
    db: &DeskDb,
    id: &str,
    provider: &str,
    auth_mode: &str,
    auth_gen: i64,
    profile_dir: &str,
) {
    let now = ts_offset(-600);
    let sql = format!(
        "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
         VALUES ({}, {}, {}, {}, 'isolated_dir', {}, 1, 0, {}, {}, {});",
        sql_str(id),
        sql_str(provider),
        sql_str(id),
        sql_str(auth_mode),
        sql_str(profile_dir),
        auth_gen,
        sql_str(&now),
        sql_str(&now),
    );
    db.with_conn(|conn| {
        conn.execute_batch(&sql)?;
        Ok(())
    })
    .expect("seed account");
}

fn seed_window(
    db: &DeskDb,
    account_id: &str,
    provider: &str,
    auth_gen: i64,
    window_id: &str,
    status: &str,
    used_percent: f64,
    used_percent_at: &str,
    resets_at: &str,
    observed_at: &str,
    source: &str,
) {
    let sql = format!(
        "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source)
         VALUES ({}, {}, {}, {}, {}, {}, {}, {}, {}, NULL, {});",
        sql_str(account_id),
        sql_str(provider),
        auth_gen,
        sql_str(window_id),
        sql_str(status),
        used_percent,
        sql_str(used_percent_at),
        sql_str(resets_at),
        sql_str(observed_at),
        sql_str(source),
    );
    db.with_conn(|conn| {
        conn.execute_batch(&sql)?;
        Ok(())
    })
    .expect("seed window");
}

async fn start_server(root: &TempRoot) -> RunningServer {
    spawn_server(test_config(root), None)
        .await
        .expect("spawn server")
}

async fn create_project(port: u16, root: &TempRoot, name: &str) -> String {
    let (st, body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        TEST_TOKEN,
        Some(json!({
            "name": name,
            "path": root.repo_dir().display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{body}");
    body["project"]["id"]
        .as_str()
        .or_else(|| body["id"].as_str())
        .expect("project id")
        .to_string()
}

fn seed_two_verified_providers(
    srv: &RunningServer,
    root: &TempRoot,
    codex_used: f64,
    agy_used: f64,
) -> (String, String) {
    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    let measured_at = ts_offset(-10);
    let obs_at = ts_offset(-5);
    let resets_at = ts_offset(7200);
    let codex_dir = root.data_dir().join("profiles/codex-a");
    let agy_dir = root.data_dir().join("profiles/agy-a");
    fs::create_dir_all(&codex_dir).expect("codex profile");
    fs::create_dir_all(&agy_dir).expect("agy profile");
    seed_account(
        db,
        "acc-codex-a",
        "codex",
        "subscription_cli",
        2,
        &codex_dir.display().to_string(),
    );
    seed_account(
        db,
        "acc-agy-a",
        "agy",
        "subscription_cli",
        1,
        &agy_dir.display().to_string(),
    );
    seed_window(
        db,
        "acc-codex-a",
        "codex",
        2,
        "weekly",
        "ok",
        codex_used,
        &measured_at,
        &resets_at,
        &obs_at,
        "official_cli",
    );
    seed_window(
        db,
        "acc-agy-a",
        "agy",
        1,
        "weekly",
        "ok",
        agy_used,
        &measured_at,
        &resets_at,
        &obs_at,
        "official_cli",
    );
    let mut probes = BTreeMap::new();
    probes.insert(
        "acc-codex-a".to_string(),
        verified_probe("subj-codex-a", 2, "ready", "verified"),
    );
    probes.insert(
        "acc-agy-a".to_string(),
        verified_probe("subj-agy-a", 1, "ready", "verified"),
    );
    write_probes(&root.data_dir(), probes);
    (measured_at, resets_at)
}

fn selection_from_headroom(headroom: &Value, provider: &str) -> Value {
    let cand = headroom["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["provider"] == provider)
        .expect("candidate");
    json!({
        "provider": cand["provider"],
        "limitingWindowId": cand["limitingWindowId"],
        "limitingUsedPercentAt": cand["limitingUsedPercentAt"],
        "authGeneration": cand["authGeneration"],
        "evaluatedAt": headroom["evaluatedAt"]
    })
}

fn count_lines(path: &Path) -> usize {
    fs::read_to_string(path)
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0)
}

async fn wait_for_turn_failed(port: u16, sid: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    loop {
        let (_, detail) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}"),
            TEST_TOKEN,
            None,
        )
        .await;
        let status = detail["turns"]
            .as_array()
            .and_then(|arr| arr.first())
            .and_then(|t| t["status"].as_str());
        if status == Some("failed") {
            return detail;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for turn failure: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn headroom_get_is_readonly_100_requests_zero_cli_spawns_and_validates_contract() {
    let root = TempRoot::new("readonly-100");
    let spawn_log = root.path().join("cli-spawns.log");
    let fake_cli = root.path().join("fake-cli");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\necho spawned >> '{}'\nexit 1\n",
            spawn_log.display()
        ),
    );
    let srv = start_server(&root).await;
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();
    let project_id = create_project(port, &root, "proj-headroom").await;
    seed_two_verified_providers(&srv, &root, 30.0, 70.0);

    for _ in 0..100 {
        let (st, body) = http_req(
            port,
            Method::GET,
            &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
            TEST_TOKEN,
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert!(body["windows"].is_array(), "missing windows: {body}");
        assert!(body["warnPercent"].is_i64(), "missing warnPercent: {body}");
        assert!(body["billing"].is_object(), "missing billing: {body}");
        let parsed: NewTaskHeadroom =
            serde_json::from_value(body["headroom"].clone()).expect("parse NewTaskHeadroom");
        assert!(parsed.validate().is_ok(), "{parsed:?}");
        assert_eq!(body["headroom"]["state"], "recommended");
        assert_eq!(body["headroom"]["recommendedProvider"], "codex");
        let claude = body["headroom"]["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .find(|c| c["provider"] == "claude")
            .expect("claude candidate");
        assert_eq!(claude["eligibility"], "blocked");
        assert_eq!(claude["reason"], "not_tracked");
    }
    assert_eq!(
        count_lines(&spawn_log),
        0,
        "headroom GET must not spawn CLI"
    );

    let (st_bad, bad) = http_req(
        port,
        Method::GET,
        "/api/usage/limits?headroom=failover",
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(st_bad, StatusCode::BAD_REQUEST, "{bad}");
    assert_eq!(bad["error"]["code"], "invalid_request");

    let (st_missing_proj, missing_proj) = http_req(
        port,
        Method::GET,
        "/api/usage/limits?headroom=new_task&projectId=proj-does-not-exist",
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(st_missing_proj, StatusCode::OK, "{missing_proj}");
    assert_eq!(missing_proj["headroom"]["state"], "unavailable");

    fs::write(
        root.data_dir().join("provider-account-probes.json"),
        "{broken",
    )
    .expect("corrupt");
    let (st_corrupt, corrupt) = http_req(
        port,
        Method::GET,
        &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(st_corrupt, StatusCode::OK, "{corrupt}");
    assert_eq!(corrupt["headroom"]["state"], "unavailable");

    srv.shutdown().await;
}

#[tokio::test]
async fn headroom_selection_strips_forged_marker_revalidates_and_blocks_all_auto_retries() {
    let root = TempRoot::new("block-retry");
    let call_log = root.path().join("calls.log");
    let mode_file = root.path().join("mode.txt");
    fs::write(&mode_file, "transient").expect("mode");
    let near_reset = (Utc::now() + TimeDelta::seconds(20)).to_rfc3339();
    let fake_cli = root.path().join("fake-cli");
    write_fake_cli(
        &fake_cli,
        &format!(
            "#!/bin/sh\necho 1 >> '{}'\nMODE=$(cat '{}')\nif [ \"$MODE\" = \"transient\" ]; then\n  echo '503 Service Unavailable: overloaded' >&2\n  exit 1\nfi\nif [ \"$MODE\" = \"auth\" ]; then\n  echo '401 Unauthorized: invalid token' >&2\n  exit 1\nfi\necho 'HTTP 429 Too Many Requests · resets {}' >&2\nexit 1\n",
            call_log.display(),
            mode_file.display(),
            near_reset
        ),
    );
    let srv = start_server(&root).await;
    srv.set_test_provider_bin(Some(fake_cli.clone()));
    srv.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(15)]));
    let port = srv.port();
    let project_id = create_project(port, &root, "proj-retry").await;
    seed_two_verified_providers(&srv, &root, 20.0, 70.0);

    let (st_set, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        TEST_TOKEN,
        Some(json!({
            "sessions": { "autoRetry": true },
            "providers": {
                "autoSwitchOnLimit": true,
                "accountFailover": {
                    "codex": {
                        "autoDowngradeModelOnLimit": true,
                        "fallbackModels": ["gpt-5.3-codex"]
                    }
                },
                "allowlist": [
                    { "provider": "codex", "model": "gpt-5.4", "account": "acc-codex-a" },
                    { "provider": "codex", "model": "gpt-5.3-codex", "account": "acc-codex-a" }
                ]
            }
        })),
    )
    .await;
    assert_eq!(st_set, StatusCode::OK);

    let (st_forge, forged) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-a",
            "cwd": root.repo_dir().display().to_string(),
            "startMeta": { "headroomSelectionConfirmed": true }
        })),
    )
    .await;
    assert_eq!(st_forge, StatusCode::CREATED, "{forged}");
    let forge_sid = forged["session"]["id"].as_str().expect("forged sid");
    let forge_meta = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_session(forge_sid)
        .expect("get forged session")
        .start_meta;
    assert_ne!(
        forge_meta
            .as_ref()
            .and_then(|m| m.get("headroomSelectionConfirmed"))
            .and_then(Value::as_bool),
        Some(true),
        "client-forged marker must be stripped: {forge_meta:?}"
    );

    let (_, h_res) = http_req(
        port,
        Method::GET,
        &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(h_res["headroom"]["recommendedProvider"], "codex");
    let sel = selection_from_headroom(&h_res["headroom"], "codex");

    let create_confirmed = |text: Option<&str>| {
        let port = port;
        let project_id = project_id.clone();
        let repo = root.repo_dir().display().to_string();
        let sel = sel.clone();
        let text = text.map(ToString::to_string);
        async move {
            let mut body = json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "accountId": "acc-codex-a",
                "model": "gpt-5.4",
                "cwd": repo,
                "headroomSelection": sel
            });
            if let Some(t) = text {
                body["text"] = json!(t);
            }
            let (st, res) =
                http_req(port, Method::POST, "/api/sessions", TEST_TOKEN, Some(body)).await;
            assert_eq!(st, StatusCode::CREATED, "{res}");
            res["session"]["id"].as_str().expect("sid").to_string()
        }
    };

    let limit_sid = create_confirmed(None).await;
    let auth_sid = create_confirmed(None).await;
    let persisted_sid = create_confirmed(None).await;

    fs::write(&mode_file, "transient").expect("set transient mode");
    let _ = fs::remove_file(&call_log);
    let transient_sid = create_confirmed(Some("run transient")).await;
    let saved_meta = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_session(&transient_sid)
        .expect("get session")
        .start_meta;
    assert_eq!(
        saved_meta
            .as_ref()
            .and_then(|m| m.get("headroomSelectionConfirmed"))
            .and_then(Value::as_bool),
        Some(true),
        "transient: {saved_meta:?}"
    );
    let transient_detail = wait_for_turn_failed(port, &transient_sid).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(
        transient_detail["turns"].as_array().expect("turns").len(),
        1
    );
    assert_eq!(
        count_lines(&call_log),
        1,
        "transient: expected 0 auto-retries"
    );

    for (mode, sid) in [("limit", &limit_sid), ("auth", &auth_sid)] {
        fs::write(&mode_file, mode).expect("set mode");
        let _ = fs::remove_file(&call_log);
        let (st_msg, msg_body) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            TEST_TOKEN,
            Some(json!({ "text": format!("run {mode}") })),
        )
        .await;
        assert!(st_msg.is_success(), "{mode}: {msg_body}");
        let detail = wait_for_turn_failed(port, sid).await;
        tokio::time::sleep(Duration::from_millis(120)).await;
        let turns = detail["turns"].as_array().expect("turns");
        assert_eq!(turns.len(), 1, "{mode}: expected 1 turn, got {detail}");
        assert_eq!(
            count_lines(&call_log),
            1,
            "{mode}: expected 0 auto-retries and 0 account switches"
        );
    }

    let (st_after_auth, after_auth) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "accountId": "acc-codex-a",
            "model": "gpt-5.4",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_after_auth, StatusCode::CONFLICT, "{after_auth}");
    assert_eq!(after_auth["error"]["code"], "headroom_changed");
    srv.shutdown().await;

    let srv2 = start_server(&root).await;
    srv2.set_test_provider_bin(Some(fake_cli));
    srv2.set_test_session_auto_retry_delays(Some(vec![Duration::from_millis(15)]));
    let port2 = srv2.port();
    let (st_after, after) = http_req(
        port2,
        Method::GET,
        &format!("/api/sessions/{persisted_sid}"),
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK, "{after}");
    let after_meta = srv2
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_session(&persisted_sid)
        .expect("get session after restart")
        .start_meta;
    assert_eq!(
        after_meta
            .as_ref()
            .and_then(|m| m.get("headroomSelectionConfirmed"))
            .and_then(Value::as_bool),
        Some(true),
        "marker must survive restart: {after_meta:?}"
    );
    fs::write(&mode_file, "limit").expect("limit mode");
    let _ = fs::remove_file(&call_log);
    let (st_msg, msg_body) = http_req(
        port2,
        Method::POST,
        &format!("/api/sessions/{persisted_sid}/messages"),
        TEST_TOKEN,
        Some(json!({ "text": "after restart" })),
    )
    .await;
    assert!(st_msg.is_success(), "{msg_body}");
    let detail2 = wait_for_turn_failed(port2, &persisted_sid).await;
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(detail2["turns"].as_array().expect("turns").len(), 1);
    assert_eq!(count_lines(&call_log), 1);

    let (st_transfer, transfer) = http_req(
        port2,
        Method::POST,
        &format!("/api/sessions/{persisted_sid}/switch-account"),
        TEST_TOKEN,
        Some(json!({
            "accountId": "acc-codex-a",
            "retryPrompt": "replay previous prompt"
        })),
    )
    .await;
    assert_eq!(st_transfer, StatusCode::CONFLICT, "{transfer}");
    assert_eq!(
        transfer["error"]["code"],
        "account_switch_retry_transfer_forbidden"
    );

    srv2.shutdown().await;
}

#[tokio::test]
async fn headroom_selection_rejects_mismatch_unsupported_stale_default_change_and_logout() {
    let root = TempRoot::new("reject-changed");
    let call_log = root.path().join("calls.log");
    let fake_cli = root.path().join("fake-cli");
    write_fake_cli(
        &fake_cli,
        &format!("#!/bin/sh\necho 1 >> '{}'\nexit 0\n", call_log.display()),
    );
    let srv = start_server(&root).await;
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();
    let project_id = create_project(port, &root, "proj-reject").await;
    seed_two_verified_providers(&srv, &root, 20.0, 70.0);

    let (_, h_res) = http_req(
        port,
        Method::GET,
        &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    let sel = selection_from_headroom(&h_res["headroom"], "codex");

    let (st_existing, existing) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "agy",
            "accountId": "acc-agy-a",
            "cwd": root.repo_dir().display().to_string()
        })),
    )
    .await;
    assert_eq!(st_existing, StatusCode::CREATED, "{existing}");
    let existing_id = existing["session"]["id"].as_str().expect("existing id");

    let (st_mismatch, mismatch) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "agy",
            "accountId": "acc-agy-a",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_mismatch, StatusCode::BAD_REQUEST, "{mismatch}");
    assert_eq!(mismatch["error"]["code"], "invalid_headroom_selection");

    let (st_kind, kind) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "workKey": "unsupported-wk",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_kind, StatusCode::BAD_REQUEST, "{kind}");
    assert_eq!(kind["error"]["code"], "invalid_headroom_selection");

    let (st_bb, bb) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "startMeta": { "blackbox": true },
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_bb, StatusCode::BAD_REQUEST, "{bb}");
    assert_eq!(bb["error"]["code"], "invalid_headroom_selection");

    let mut forged_sel = sel.clone();
    forged_sel["headroomSelectionConfirmed"] = json!(true);
    let (st_forbid, forbid) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": forged_sel
        })),
    )
    .await;
    assert_eq!(st_forbid, StatusCode::BAD_REQUEST, "{forbid}");
    assert_eq!(forbid["error"]["code"], "invalid_headroom_selection");

    let mut stale_sel = sel.clone();
    stale_sel["evaluatedAt"] = json!(ts_offset(-120));
    let (st_stale, stale) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": stale_sel
        })),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "headroom_changed");

    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    let codex_b_dir = root.data_dir().join("profiles/codex-b");
    fs::create_dir_all(&codex_b_dir).expect("codex-b dir");
    seed_account(
        db,
        "acc-codex-b",
        "codex",
        "subscription_cli",
        1,
        &codex_b_dir.display().to_string(),
    );
    let measured_b = ts_offset(-5);
    let resets_b = ts_offset(7200);
    seed_window(
        db,
        "acc-codex-b",
        "codex",
        1,
        "weekly",
        "ok",
        90.0,
        &measured_b,
        &resets_b,
        &measured_b,
        "official_cli",
    );
    let mut probes = BTreeMap::new();
    probes.insert(
        "acc-codex-a".to_string(),
        verified_probe("subj-codex-a", 2, "ready", "verified"),
    );
    probes.insert(
        "acc-codex-b".to_string(),
        verified_probe("subj-codex-b", 1, "ready", "verified"),
    );
    probes.insert(
        "acc-agy-a".to_string(),
        verified_probe("subj-agy-a", 1, "ready", "verified"),
    );
    write_probes(&root.data_dir(), probes.clone());

    let (_, h_ambig) = http_req(
        port,
        Method::GET,
        &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(h_ambig["headroom"]["state"], "insufficient_data");
    let codex_ambig = h_ambig["headroom"]["candidates"]
        .as_array()
        .expect("candidates")
        .iter()
        .find(|c| c["provider"] == "codex")
        .expect("codex");
    assert_eq!(codex_ambig["reason"], "account_selection_required");

    let (st_def, def_body) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}"),
        TEST_TOKEN,
        Some(json!({ "defaultAccounts": { "codex": "acc-codex-b" } })),
    )
    .await;
    assert_eq!(st_def, StatusCode::OK, "{def_body}");
    let (st_changed_def, changed_def) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_changed_def, StatusCode::CONFLICT, "{changed_def}");
    assert_eq!(changed_def["error"]["code"], "headroom_changed");

    let (st_def_a, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}"),
        TEST_TOKEN,
        Some(json!({ "defaultAccounts": { "codex": "acc-codex-a" } })),
    )
    .await;
    assert_eq!(st_def_a, StatusCode::OK);
    probes.insert(
        "acc-codex-a".to_string(),
        verified_probe("subj-codex-a", 2, "needs_login", "needs_login"),
    );
    write_probes(&root.data_dir(), probes);
    let (st_logout, logout) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": sel
        })),
    )
    .await;
    assert_eq!(st_logout, StatusCode::CONFLICT, "{logout}");
    assert_eq!(logout["error"]["code"], "headroom_changed");

    let (st_existing_after, existing_after) = http_req(
        port,
        Method::GET,
        &format!("/api/sessions/{existing_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    assert_eq!(st_existing_after, StatusCode::OK);
    assert_eq!(existing_after["session"]["provider"], "agy");
    assert_eq!(existing_after["session"]["accountId"], "acc-agy-a");
    assert_eq!(
        count_lines(&call_log),
        0,
        "no rejected session may spawn CLI"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn headroom_selection_rechecks_at_creation_when_auth_generation_changes_after_validation() {
    let root = TempRoot::new("recheck-create");
    let srv = start_server(&root).await;
    let port = srv.port();
    let project_id = create_project(port, &root, "proj-recheck").await;
    seed_two_verified_providers(&srv, &root, 20.0, 70.0);

    let (_, h_res) = http_req(
        port,
        Method::GET,
        &format!("/api/usage/limits?headroom=new_task&projectId={project_id}"),
        TEST_TOKEN,
        None,
    )
    .await;
    let create_body = json!({
        "projectId": project_id,
        "role": "agent",
        "provider": "codex",
        "accountId": "acc-codex-a",
        "cwd": root.repo_dir().display().to_string(),
        "headroomSelection": selection_from_headroom(&h_res["headroom"], "codex")
    });
    let (st_control, control) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(create_body.clone()),
    )
    .await;
    assert_eq!(st_control, StatusCode::CREATED, "{control}");

    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    let sessions_before = db
        .list_sessions(None, None, None, true)
        .expect("sessions before")
        .len();

    let probes_path = root.data_dir().join("provider-account-probes.json");
    let valid_probes = fs::read_to_string(&probes_path).expect("read probes");
    let staged_dir = root.path().join("staged");
    fs::create_dir_all(&staged_dir).expect("staged dir");
    let mut changed_probes = BTreeMap::new();
    changed_probes.insert(
        "acc-codex-a".to_string(),
        verified_probe("subj-codex-a", 3, "ready", "verified"),
    );
    changed_probes.insert(
        "acc-agy-a".to_string(),
        verified_probe("subj-agy-a", 1, "ready", "verified"),
    );
    write_probes(&staged_dir, changed_probes);
    let staged_path = staged_dir.join("provider-account-probes.json");
    fs::remove_file(&probes_path).expect("remove probes");
    let mkfifo_status = std::process::Command::new("mkfifo")
        .arg(&probes_path)
        .status()
        .expect("run mkfifo");
    assert!(mkfifo_status.success(), "mkfifo failed");
    let feeder = std::thread::spawn(move || {
        let mut pipe = fs::OpenOptions::new()
            .write(true)
            .open(&probes_path)
            .expect("open probes pipe");
        fs::rename(&staged_path, &probes_path).expect("swap probes");
        pipe.write_all(valid_probes.as_bytes())
            .expect("write valid probes");
    });

    let (st_changed, changed) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(create_body),
    )
    .await;
    assert_eq!(st_changed, StatusCode::CONFLICT, "{changed}");
    assert_eq!(changed["error"]["code"], "headroom_changed");
    feeder.join().expect("probe feeder");
    assert_eq!(
        db.list_sessions(None, None, None, true)
            .expect("sessions after")
            .len(),
        sessions_before,
        "a changed recommendation must not create a session"
    );

    srv.shutdown().await;
}

#[tokio::test]
async fn multi_account_flag_preserves_account_selection_required_over_headroom_selection() {
    let root = TempRoot::new("multi-flag-precedence");
    let srv = start_server(&root).await;
    let port = srv.port();
    let project_id = create_project(port, &root, "proj-multi").await;
    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    let c1 = root.data_dir().join("profiles/c1");
    let c2 = root.data_dir().join("profiles/c2");
    fs::create_dir_all(&c1).expect("c1");
    fs::create_dir_all(&c2).expect("c2");
    seed_account(
        db,
        "acc-c1",
        "codex",
        "subscription_cli",
        1,
        &c1.display().to_string(),
    );
    seed_account(
        db,
        "acc-c2",
        "codex",
        "subscription_cli",
        1,
        &c2.display().to_string(),
    );
    srv.shutdown().await;

    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind port");
    let child_port = listener.local_addr().expect("local addr").port();
    drop(listener);

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut child = af_desk_server::git_env::command_std_without_git_env(bin)
        .env("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .arg("--host")
        .arg("127.0.0.1")
        .arg("--port")
        .arg(child_port.to_string())
        .arg("--data-dir")
        .arg(root.data_dir())
        .arg("--lock-home")
        .arg(root.lock_dir())
        .arg("--migrations-dir")
        .arg(af_desk_db::test_support::migrations_dir())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .expect("spawn child server");

    let ready_deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let ok = TcpStream::connect(("127.0.0.1", child_port)).await.is_ok();
        if ok {
            break;
        }
        assert!(
            tokio::time::Instant::now() < ready_deadline,
            "child server did not become ready"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (st, body) = http_req(
        child_port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "cwd": root.repo_dir().display().to_string(),
            "headroomSelection": {
                "provider": "codex",
                "limitingWindowId": "weekly",
                "limitingUsedPercentAt": ts_offset(-10),
                "authGeneration": 1,
                "evaluatedAt": ts_offset(-5)
            }
        })),
    )
    .await;

    let _ = child.kill();
    let _ = child.wait();

    assert_eq!(st, StatusCode::CONFLICT, "{body}");
    assert_eq!(body["error"]["code"], "account_selection_required");
}
