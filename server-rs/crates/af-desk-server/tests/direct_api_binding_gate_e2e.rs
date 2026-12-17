#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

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
        "af-desk-direct-binding-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct TestServer {
    port: u16,
    root_dir: PathBuf,
    state: Arc<ServerState>,
    srv_task: tokio::task::JoinHandle<()>,
}

impl TestServer {
    async fn start(label: &str, prepare_data_dir: impl FnOnce(&Path)) -> Self {
        let root_dir = temp_dir(label);
        let data_dir = root_dir.join("data");
        let lock_dir = root_dir.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        prepare_data_dir(&data_dir);

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.14-direct-binding".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-direct-binding-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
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
        let srv_task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });

        Self {
            port,
            root_dir,
            state,
            srv_task,
        }
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (StatusCode, Value) {
        self.send_with(TEST_TOKEN, method, path, json_body).await
    }

    async fn send_with(
        &self,
        token: &str,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = match json_body {
            Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
            None => bytes::Bytes::new(),
        };
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {token}"));
        if json_body.is_some() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder.body(Full::new(bytes)).expect("req");
        let resp = sender.send_request(req).await.expect("send");
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes()
            .to_vec();
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, parsed)
    }

    fn shutdown(self) {
        self.srv_task.abort();
        self.state.release_lock();
        let _ = fs::remove_dir_all(&self.root_dir);
    }

    async fn pair(&self, scope: &str) -> String {
        let (status, issued) = self
            .send(
                "POST",
                "/api/network/mobile-pair",
                Some(&json!({ "scope": scope, "allowLoopback": true })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let code = issued["code"].as_str().expect("pair code").to_string();
        let (status, exchanged) = self
            .send(
                "POST",
                "/api/auth/pair/exchange",
                Some(&json!({"code": code, "deviceName": "phone", "scope": scope})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    async fn bindings(&self) -> Vec<Value> {
        let (status, listed) = self.send("GET", "/api/bots/provider-bindings", None).await;
        assert_eq!(status, StatusCode::OK, "{listed}");
        listed["bindings"]
            .as_array()
            .or_else(|| listed.as_array())
            .expect("bindings array")
            .clone()
    }
}

const DIRECT_API_HARNESSES: [(&str, &str); 3] = [
    ("anthropic-messages", "providers.anthropic_messages"),
    ("openai-responses", "providers.openai_responses"),
    (
        "google-generate-content",
        "providers.google_generate_content",
    ),
];

fn direct_body(harness: &str) -> Value {
    json!({
        "harness": harness,
        "accountId": "acc-direct",
        "model": "explicit-model",
        "authMode": "vault_ref"
    })
}

#[tokio::test]
async fn put_direct_api_binding_by_mobile_standard_is_owner_required_without_writes() {
    let srv = TestServer::start("mobile-standard", |_| {}).await;
    let mobile = srv.pair("mobile:standard").await;
    let before = srv.bindings().await;
    for (harness, _) in DIRECT_API_HARNESSES {
        let (status, resp) = srv
            .send_with(
                &mobile,
                "PUT",
                "/api/bots/provider-bindings/bind-direct",
                Some(&direct_body(harness)),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{harness}: {resp}");
        assert_eq!(resp["error"]["code"], "owner_required", "{resp}");
    }
    assert_eq!(srv.bindings().await, before);
    srv.shutdown();
}

#[tokio::test]
async fn put_direct_api_binding_checks_owner_before_flag_for_every_malformed_shape() {
    let srv = TestServer::start("owner-first", |_| {}).await;
    let mobile = srv.pair("mobile:standard").await;
    for body in [
        json!({"harness": " openai-responses "}),
        json!({"harness": "anthropic-messages", "model": "default", "endpoint": "https://x.test"}),
        json!({"harness": "google-generate-content", "vaultRef": "vault:x", "adapter": "a"}),
    ] {
        let (status, resp) = srv
            .send_with(
                &mobile,
                "PUT",
                "/api/bots/provider-bindings/bind-direct",
                Some(&body),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{body}: {resp}");
        assert_eq!(resp["error"]["code"], "owner_required", "{resp}");
    }
    assert!(srv.bindings().await.is_empty());
    srv.shutdown();
}

#[tokio::test]
async fn put_direct_api_binding_by_owner_is_capability_unavailable_without_writes() {
    let srv = TestServer::start("owner-disabled", |_| {}).await;
    let before = srv.bindings().await;
    for (harness, capability) in DIRECT_API_HARNESSES {
        let (status, resp) = srv
            .send(
                "PUT",
                "/api/bots/provider-bindings/bind-direct",
                Some(&direct_body(harness)),
            )
            .await;
        assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{harness}: {resp}");
        assert_eq!(resp["error"]["code"], "capability_unavailable", "{resp}");
        assert_eq!(resp["error"]["capability"], capability, "{resp}");
        assert_eq!(resp["error"]["reason"], "disabled", "{resp}");
    }
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-direct",
            Some(&json!({"harness": " OpenAI-Responses "})),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(srv.bindings().await, before);
    srv.shutdown();
}

#[tokio::test]
async fn put_binding_for_existing_harnesses_and_unknown_ids_is_unchanged() {
    let srv = TestServer::start("legacy-unchanged", |_| {}).await;
    let (status, saved) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-codex",
            Some(&json!({"harness": "codex", "model": "gpt-5", "authMode": "host_cli_login"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let mobile = srv.pair("mobile:standard").await;
    let (status, resp) = srv
        .send_with(
            &mobile,
            "PUT",
            "/api/bots/provider-bindings/bind-codex-mobile",
            Some(&json!({"harness": "claude-code", "model": "m", "authMode": "host_cli_login"})),
        )
        .await;
    assert_ne!(resp["error"]["code"], "owner_required", "{status}: {resp}");
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-unknown",
            Some(&json!({"harness": "opencode", "model": "m"})),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["error"]["code"], "unsupported_harness", "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn put_binding_without_account_key_keeps_the_linked_account() {
    let srv = TestServer::start("account-keep", |_| {}).await;
    let (status, account) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({"id": "acc-keep", "providerKind": "claude", "label": "Keep"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{account}");
    let (status, saved) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-keep",
            Some(&json!({
                "harness": "claude-code", "model": "m1", "authMode": "host_cli_login",
                "accountId": "acc-keep"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let (status, resaved) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-keep",
            Some(&json!({"harness": "claude-code", "model": "m2", "authMode": "host_cli_login"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resaved}");
    assert_eq!(resaved["accountId"], "acc-keep");
    let listed = srv.bindings().await;
    let row = listed
        .iter()
        .find(|b| b["bindingId"] == "bind-keep")
        .expect("binding listed");
    assert_eq!(row["model"], "m2");
    assert_eq!(row["accountId"], "acc-keep");
    srv.shutdown();
}

fn selection_db(label: &str, settings: Option<Value>) -> (PathBuf, af_desk_db::DeskDb) {
    let dir = temp_dir(label);
    let db = seed_selection(&dir, settings);
    (dir, db)
}

fn seed_selection(dir: &Path, settings: Option<Value>) -> af_desk_db::DeskDb {
    if let Some(settings) = settings {
        fs::write(
            dir.join("settings.json"),
            serde_json::to_vec(&settings).expect("encode settings"),
        )
        .expect("write settings");
    }
    let db = af_desk_db::DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.create_provider_account(&json!({
        "id": "acc-direct",
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-direct.apiKey"
    }))
    .expect("direct account");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings \
             (binding_id, harness, model, auth_mode, vault_ref, account_id) \
             VALUES ('bind-direct', 'openai-responses', 'm1', 'vault_ref', \
             'vault:provider.acc-direct.apiKey', 'acc-direct')",
            [],
        )?;
        Ok(())
    })
    .expect("direct binding row");
    db.upsert_provider_binding(
        "bind-codex",
        &json!({"harness": "codex", "model": "gpt-5", "authMode": "host_cli_login"}),
    )
    .expect("installed binding");
    for (bot_id, extra) in [
        ("b-empty-direct", json!({"bindingId": "bind-direct"})),
        (
            "b-installed-pref",
            json!({"bindingId": "bind-direct", "agentHarness": "codex"}),
        ),
        (
            "b-direct-pref",
            json!({
                "bindingId": "bind-direct",
                "agentHarness": "openai-responses",
                "accountId": "acc-direct",
                "model": "m2"
            }),
        ),
        (
            "b-installed",
            json!({"bindingId": "bind-codex", "agentHarness": "codex"}),
        ),
    ] {
        let mut body = json!({"botId": bot_id, "slug": bot_id, "displayName": bot_id});
        for (k, v) in extra.as_object().expect("object") {
            body[k] = v.clone();
        }
        db.create_bot(&body).expect("create bot");
    }
    db
}

fn db_code(err: &af_desk_db::DbError) -> &'static str {
    match err {
        af_desk_db::DbError::CapabilityUnavailable {
            capability, reason, ..
        } => {
            assert_eq!(capability.id(), "providers.openai_responses");
            assert_eq!(reason.as_str(), "disabled");
            "capability_unavailable"
        }
        af_desk_db::DbError::Conflict { code, .. }
        | af_desk_db::DbError::Forbidden { code, .. }
        | af_desk_db::DbError::InvalidInput { code, .. }
        | af_desk_db::DbError::NotFound { code, .. } => code,
        other => panic!("unexpected db error: {other:?}"),
    }
}

#[test]
fn p18_direct_binding_with_empty_preference_never_falls_back_to_the_default_cli() {
    let (dir, db) = selection_db("p18-exec", None);
    for resolved in [
        af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "b-empty-direct"),
        af_desk_server::bot_chat_runner::resolve_bot_provider_target(&db, "b-empty-direct"),
    ] {
        let err = resolved.expect_err("a direct API binding must not run an installed CLI");
        assert_eq!(db_code(&err), "capability_unavailable");
    }
    let rejection = af_desk_server::bot_chat_runner::bot_turn_provider_rejection(
        &db,
        "b-empty-direct",
        None,
        af_desk_server::providers::BotTurnContext::Direct,
        None,
    )
    .expect("precheck");
    match rejection {
        Some(af_desk_server::providers::ProviderError::CapabilityUnavailable {
            capability,
            reason,
            ..
        }) => {
            assert_eq!(capability.id(), "providers.openai_responses");
            assert_eq!(reason.as_str(), "disabled");
        }
        other => panic!("expected a 503 capability rejection, got {other:?}"),
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn p15_conflicting_preference_and_binding_reject_before_any_provider_starts() {
    let (dir, db) = selection_db("p15-exec", None);
    for resolved in [
        af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "b-installed-pref"),
        af_desk_server::bot_chat_runner::resolve_bot_provider_target(&db, "b-installed-pref"),
    ] {
        let err = resolved.expect_err("installed preference with a direct binding must not start");
        assert_eq!(db_code(&err), "binding_selection_conflict");
    }
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "b-direct-pref")
        .expect_err("direct preference must not start while the runtime flag is disabled");
    assert_eq!(db_code(&err), "capability_unavailable");
    let (provider, _, _) =
        af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "b-installed")
            .expect("installed selections keep their behavior");
    assert_eq!(provider, "codex");
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn direct_selection_keeps_policy_order_stop_then_provider_off_then_flag() {
    let (dir, db) = selection_db(
        "order-exec",
        Some(json!({"providers": {"disabled": ["openai-responses"]}})),
    );
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "b-empty-direct")
        .expect_err("disabled direct runtime");
    assert_eq!(db_code(&err), "provider_disabled");
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider_target(&db, "b-empty-direct")
        .expect_err("target resolution reports provider-off before the flag");
    assert_eq!(db_code(&err), "provider_disabled");
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider_target(&db, "b-direct-pref")
        .expect_err("direct preference reports provider-off before the flag");
    assert_eq!(db_code(&err), "provider_disabled");
    db.set_estop(true).expect("estop on");
    for bot in ["b-empty-direct", "b-installed-pref"] {
        let err = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, bot)
            .expect_err("estop stops direct selections first");
        assert_eq!(db_code(&err), "estop_active", "{bot}");
    }
    let _ = fs::remove_dir_all(&dir);
}

fn assert_capability_unavailable(status: StatusCode, resp: &Value, what: &str) {
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{what}: {resp}");
    assert_eq!(
        resp["error"]["code"], "capability_unavailable",
        "{what}: {resp}"
    );
    assert_eq!(
        resp["error"]["capability"], "providers.openai_responses",
        "{what}: {resp}"
    );
    assert_eq!(resp["error"]["reason"], "disabled", "{what}: {resp}");
    assert!(
        resp["error"]["message"]
            .as_str()
            .is_some_and(|msg| !msg.trim().is_empty()),
        "{what}: {resp}"
    );
}

#[tokio::test]
async fn direct_api_bound_bot_routes_answer_503_capability_unavailable() {
    let srv = TestServer::start("http-503", |data_dir| {
        seed_selection(data_dir, None)
            .close()
            .expect("close seed db");
    })
    .await;
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/workflows/wf-missing/run",
            Some(&json!({})),
        )
        .await;
    assert_capability_unavailable(status, &resp, "workflow run");
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/routines",
            Some(&json!({"name": "daily", "cron": "0 9 * * *", "prompt": "hi"})),
        )
        .await;
    assert_capability_unavailable(status, &resp, "routine create");
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-installed/workflows/wf-missing/run",
            Some(&json!({})),
        )
        .await;
    assert_ne!(
        status,
        StatusCode::SERVICE_UNAVAILABLE,
        "installed bot: {resp}"
    );
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_bound_bot_routes_report_provider_disabled_before_the_flag() {
    let srv = TestServer::start("http-order", |data_dir| {
        seed_selection(
            data_dir,
            Some(json!({"providers": {"disabled": ["openai-responses"]}})),
        )
        .close()
        .expect("close seed db");
    })
    .await;
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/workflows/wf-missing/run",
            Some(&json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "provider_disabled", "{resp}");
    srv.shutdown();
}
