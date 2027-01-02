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
            enable_ssh_attach: false,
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
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        srv.state
            .direct_api
            .set_test_runtime_enabled(runtime, false);
    }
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
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        srv.state.direct_api.set_test_runtime_enabled(runtime, true);
    }
    srv.state.direct_api.set_test_vault_accessible(Some(false));
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-direct",
            Some(&direct_body("openai-responses")),
        )
        .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE, "{resp}");
    assert_eq!(resp["error"]["reason"], "missing_dependency", "{resp}");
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
async fn direct_api_bound_bot_routes_reject_automation_and_routine_p14() {
    let srv = TestServer::start("http-p14", |data_dir| {
        seed_selection(
            data_dir,
            Some(json!({"providers": {"httpEndpointHosts": ["api.openai.com"]}})),
        )
        .close()
        .expect("close seed db");
    })
    .await;
    srv.state.direct_api.set_test_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        false,
    );
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/workflows/wf-missing/run",
            Some(&json!({})),
        )
        .await;
    assert_capability_unavailable(status, &resp, "workflow run while unapproved");
    srv.state.direct_api.set_test_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        true,
    );
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/workflows/wf-missing/run",
            Some(&json!({})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(
        resp["error"]["code"], "direct_api_owner_only_required",
        "{resp}"
    );
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/routines",
            Some(&json!({"name": "daily", "cron": "0 9 * * *", "prompt": "hi"})),
        )
        .await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(
        resp["error"]["code"], "direct_api_owner_only_required",
        "{resp}"
    );
    srv.state.direct_api.set_test_runtime_enabled(
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        false,
    );
    let (status, resp) = srv
        .send(
            "POST",
            "/api/bots/b-empty-direct/routines",
            Some(&json!({"name": "daily", "cron": "0 9 * * *", "prompt": "hi"})),
        )
        .await;
    assert_capability_unavailable(status, &resp, "routine create while disabled");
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

#[tokio::test]
async fn a_bot_is_told_why_a_direct_api_binding_could_not_answer() {
    for (settings, code) in [
        (None, "capability_unavailable"),
        (
            Some(json!({"providers": {"disabled": ["openai-responses"]}})),
            "provider_disabled",
        ),
    ] {
        let srv = TestServer::start("answer-reason", |data_dir| {
            seed_selection(data_dir, settings)
                .close()
                .expect("close seed db");
        })
        .await;
        if code == "capability_unavailable" {
            srv.state.direct_api.set_test_runtime_enabled(
                af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
                false,
            );
        }
        for (clear_bot_model, provider, blocked) in [
            (true, "openai-responses", code),
            (false, "codex", "binding_selection_conflict"),
        ] {
            let (status, told) = srv
                .send(
                    "POST",
                    "/api/bots/b-installed/binding/preview",
                    Some(&json!({
                        "bindingId": "bind-direct",
                        "expectedBindingGeneration": 1,
                        "clearBotModel": clear_bot_model,
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{told}");
            let change = &told["answerChanges"][0];
            assert_eq!(change["before"]["provider"], "codex", "{told}");
            assert_eq!(change["after"]["provider"], provider, "{told}");
            assert_eq!(change["blocked"]["code"], blocked, "{told}");
        }
        for (bot_id, expected) in [
            ("b-empty-direct", code),
            ("b-direct-pref", code),
            ("b-installed-pref", "binding_selection_conflict"),
        ] {
            let (status, stored) = srv.send("GET", &format!("/api/bots/{bot_id}"), None).await;
            assert_eq!(status, StatusCode::OK, "{stored}");
            assert_eq!(
                stored["bot"]["answeredBy"]["error"]["code"], expected,
                "{bot_id}: {stored}"
            );
        }
        srv.state.direct_api.set_test_runtime_enabled(
            af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
            true,
        );
        srv.state.direct_api.set_test_vault_accessible(Some(true));
        let (status, stored) = srv.send("GET", "/api/bots/b-empty-direct", None).await;
        assert_eq!(status, StatusCode::OK, "{stored}");
        let expected = if code == "capability_unavailable" {
            "direct_api_host_not_allowed"
        } else {
            code
        };
        assert_eq!(
            stored["bot"]["answeredBy"]["error"]["code"], expected,
            "the view must follow the runtime the server really has: {stored}"
        );
        srv.shutdown();
    }
}

use af_desk_db::{DirectApiCallId, DirectApiCallLedger, DirectApiCallStatus, DirectApiTokenRates};
use af_desk_server::direct_api::{
    DirectApiRuntime, LoopbackDirectApiTransport, LoopbackTransportBuilder,
    StaticDirectApiPricingCatalog,
};
use hyper::Response;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use std::net::SocketAddr;
use std::sync::Mutex;
use std::time::Duration;
use tokio::net::TcpListener;
use tokio::sync::Notify;

const RUNTIMES: [DirectApiRuntime; 3] = [
    DirectApiRuntime::AnthropicMessages,
    DirectApiRuntime::OpenaiResponses,
    DirectApiRuntime::GoogleGenerateContent,
];

fn runtime_id(runtime: DirectApiRuntime) -> &'static str {
    match runtime {
        DirectApiRuntime::AnthropicMessages => "anthropic-messages",
        DirectApiRuntime::OpenaiResponses => "openai-responses",
        DirectApiRuntime::GoogleGenerateContent => "google-generate-content",
    }
}

fn runtime_capability_id(runtime: DirectApiRuntime) -> &'static str {
    match runtime {
        DirectApiRuntime::AnthropicMessages => "providers.anthropic_messages",
        DirectApiRuntime::OpenaiResponses => "providers.openai_responses",
        DirectApiRuntime::GoogleGenerateContent => "providers.google_generate_content",
    }
}

fn runtime_host(runtime: DirectApiRuntime) -> &'static str {
    af_desk_db::direct_api_binding::direct_api_fixed_host(runtime_id(runtime)).expect("fixed host")
}

fn runtime_model(runtime: DirectApiRuntime) -> &'static str {
    match runtime {
        DirectApiRuntime::AnthropicMessages => "claude-e2e-model",
        DirectApiRuntime::OpenaiResponses => "gpt-4.1-e2e",
        DirectApiRuntime::GoogleGenerateContent => "gemini-e2e-model",
    }
}

fn e2e_rates() -> DirectApiTokenRates {
    DirectApiTokenRates {
        rate_revision: 1,
        input_micro_usd_per_m: 1_000_000,
        cache_read_micro_usd_per_m: 100_000,
        cache_write_micro_usd_per_m: 1_200_000,
        cache_write_micro_usd_per_m_by_ttl: None,
        output_micro_usd_per_m: 2_000_000,
        reasoning_micro_usd_per_m: 3_000_000,
    }
}

fn tool_call_payload(runtime: DirectApiRuntime, call_id: &str, tool_name: &str) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "id": "msg_1",
            "type": "message",
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [{
                "type": "tool_use",
                "id": call_id,
                "name": tool_name,
                "input": {}
            }],
            "usage": {
                "input_tokens": 100,
                "output_tokens": 20,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "id": "resp_1",
            "status": "completed",
            "output": [{
                "type": "function_call",
                "call_id": call_id,
                "name": tool_name,
                "arguments": "{}"
            }],
            "usage": {
                "input_tokens": 100,
                "output_tokens": 20
            }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {
                            "id": call_id,
                            "name": tool_name,
                            "args": {}
                        }
                    }]
                }
            }],
            "usageMetadata": {
                "promptTokenCount": 100,
                "candidatesTokenCount": 20
            }
        }),
    }
}

fn duplicate_tool_call_payload(runtime: DirectApiRuntime, call_id: &str) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "id": "msg_dup",
            "type": "message",
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [
                { "type": "tool_use", "id": call_id, "name": "bot_status", "input": {} },
                { "type": "tool_use", "id": call_id, "name": "bot_status", "input": {} }
            ],
            "usage": {
                "input_tokens": 50,
                "output_tokens": 10,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "id": "resp_dup",
            "status": "completed",
            "output": [
                { "type": "function_call", "call_id": call_id, "name": "bot_status", "arguments": "{}" },
                { "type": "function_call", "call_id": call_id, "name": "bot_status", "arguments": "{}" }
            ],
            "usage": { "input_tokens": 50, "output_tokens": 10 }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [
                        { "functionCall": { "id": call_id, "name": "bot_status", "args": {} } },
                        { "functionCall": { "id": call_id, "name": "bot_status", "args": {} } }
                    ]
                }
            }],
            "usageMetadata": { "promptTokenCount": 50, "candidatesTokenCount": 10 }
        }),
    }
}

fn final_text_payload(runtime: DirectApiRuntime, text: &str) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "id": "msg_2",
            "type": "message",
            "role": "assistant",
            "stop_reason": "end_turn",
            "content": [{ "type": "text", "text": text }],
            "usage": {
                "input_tokens": 120,
                "output_tokens": 30,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "id": "resp_2",
            "status": "completed",
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [{ "type": "output_text", "text": text }]
            }],
            "usage": { "input_tokens": 120, "output_tokens": 30 }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{ "text": text }]
                }
            }],
            "usageMetadata": {
                "promptTokenCount": 120,
                "candidatesTokenCount": 30
            }
        }),
    }
}

fn unfinished_payload(runtime: DirectApiRuntime, refused: bool) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "id": "msg_cut",
            "type": "message",
            "role": "assistant",
            "stop_reason": if refused { "refusal" } else { "max_tokens" },
            "content": [{ "type": "text", "text": "half-an-answer" }],
            "usage": {
                "input_tokens": 120,
                "output_tokens": 30,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "id": "resp_cut",
            "status": if refused { "completed" } else { "incomplete" },
            "incomplete_details": if refused {
                Value::Null
            } else {
                json!({ "reason": "max_output_tokens" })
            },
            "output": [{
                "type": "message",
                "role": "assistant",
                "content": [if refused {
                    json!({ "type": "refusal", "refusal": "half-an-answer" })
                } else {
                    json!({ "type": "output_text", "text": "half-an-answer" })
                }]
            }],
            "usage": { "input_tokens": 120, "output_tokens": 30 }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": if refused { "SAFETY" } else { "MAX_TOKENS" },
                "content": {
                    "role": "model",
                    "parts": [{ "text": "half-an-answer" }]
                }
            }],
            "usageMetadata": {
                "promptTokenCount": 120,
                "candidatesTokenCount": 30
            }
        }),
    }
}

enum FakeStep {
    Json(Value),
    GatedJson {
        body: Value,
        entered: Arc<Notify>,
        proceed: Arc<Notify>,
    },
    DropConnection,
}

struct FakeProviderServer {
    addr: SocketAddr,
    requests: Arc<Mutex<Vec<(String, Value)>>>,
    task: tokio::task::JoinHandle<()>,
}

impl FakeProviderServer {
    async fn start(mut steps: Vec<FakeStep>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind fake");
        let addr = listener.local_addr().expect("fake addr");
        steps.reverse();
        let queue = Arc::new(Mutex::new(steps));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let req_log = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let queue = Arc::clone(&queue);
                let req_log = Arc::clone(&req_log);
                let next_step = queue.lock().expect("queue").pop();
                if matches!(next_step, Some(FakeStep::DropConnection)) {
                    let mut buf = [0u8; 4096];
                    let _ = tokio::io::AsyncReadExt::read(
                        &mut tokio::io::BufStream::new(stream),
                        &mut buf,
                    )
                    .await;
                    req_log
                        .lock()
                        .expect("req_log")
                        .push(("dropped".to_string(), Value::Null));
                    continue;
                }
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let cell = Arc::new(Mutex::new(next_step));
                    let service = service_fn(move |req: Request<hyper::body::Incoming>| {
                        let req_log = Arc::clone(&req_log);
                        let cell = Arc::clone(&cell);
                        async move {
                            let uri = req.uri().to_string();
                            let bytes = req
                                .into_body()
                                .collect()
                                .await
                                .map(|b| b.to_bytes())
                                .unwrap_or_default();
                            let body: Value = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                            req_log.lock().expect("req_log").push((uri, body));
                            let step = cell.lock().expect("cell").take();
                            let resp_body = match step {
                                Some(FakeStep::Json(v)) => v,
                                Some(FakeStep::GatedJson {
                                    body,
                                    entered,
                                    proceed,
                                }) => {
                                    entered.notify_one();
                                    proceed.notified().await;
                                    body
                                }
                                Some(FakeStep::DropConnection) | None => json!({"error": "none"}),
                            };
                            Ok::<_, std::convert::Infallible>(
                                Response::builder()
                                    .status(StatusCode::OK)
                                    .header("content-type", "application/json")
                                    .body(Full::new(bytes::Bytes::from(
                                        serde_json::to_vec(&resp_body).expect("encode"),
                                    )))
                                    .expect("response"),
                            )
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, service).await;
                });
            }
        });
        Self {
            addr,
            requests,
            task,
        }
    }

    fn hits(&self) -> usize {
        self.requests.lock().expect("req_log").len()
    }

    fn recorded(&self) -> Vec<(String, Value)> {
        self.requests.lock().expect("req_log").clone()
    }
}

impl Drop for FakeProviderServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl TestServer {
    async fn start_at_root(root_dir: PathBuf, label: &str) -> Self {
        let data_dir = root_dir.join("data");
        let lock_dir = root_dir.join("lock");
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
            version: "0.7.14-direct-e2e".to_string(),
            host_mode: HostMode::Normal,
            attach_port: None,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-direct-e2e-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir),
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

    async fn send_with_headers(
        &self,
        token: &str,
        method: &str,
        path: &str,
        json_body: Option<&Value>,
    ) -> (StatusCode, Option<String>, Value) {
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
        let cache_control = resp
            .headers()
            .get(http::header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .map(ToString::to_string);
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes()
            .to_vec();
        let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, cache_control, parsed)
    }

    fn shutdown_keep_files(self) -> PathBuf {
        self.srv_task.abort();
        self.state.release_lock();
        self.root_dir
    }

    fn db(&self) -> Arc<af_desk_db::DeskDb> {
        Arc::clone(self.state.db.as_ref().expect("db"))
    }
}

fn configure_loopback_runtime(
    srv: &TestServer,
    runtime: DirectApiRuntime,
    model: &str,
    addr: SocketAddr,
    isolate_one: bool,
) {
    let transport = LoopbackDirectApiTransport::for_loopback(
        addr,
        Duration::from_secs(5),
        Duration::from_secs(10),
    )
    .expect("loopback transport");
    let catalog: StaticDirectApiPricingCatalog = [(runtime, model.to_string(), e2e_rates())]
        .into_iter()
        .collect();
    srv.state.direct_api.set_test_transport(Arc::new(transport));
    srv.state.direct_api.set_test_pricing(Arc::new(catalog));
    if isolate_one {
        for other in [
            DirectApiRuntime::AnthropicMessages,
            DirectApiRuntime::OpenaiResponses,
            DirectApiRuntime::GoogleGenerateContent,
        ] {
            srv.state
                .direct_api
                .set_test_runtime_enabled(other, other == runtime);
        }
    } else {
        srv.state.direct_api.set_test_runtime_enabled(runtime, true);
    }
}

async fn setup_direct_bot(
    srv: &TestServer,
    runtime: DirectApiRuntime,
    cap_micro_usd: i64,
    bot_id: &str,
    account_id: &str,
    binding_id: &str,
) -> (String, String, i64) {
    setup_direct_bot_with_model(
        srv,
        runtime,
        cap_micro_usd,
        bot_id,
        account_id,
        binding_id,
        runtime_model(runtime),
    )
    .await
}

async fn setup_direct_bot_with_model(
    srv: &TestServer,
    runtime: DirectApiRuntime,
    cap_micro_usd: i64,
    bot_id: &str,
    account_id: &str,
    binding_id: &str,
    model: &str,
) -> (String, String, i64) {
    let kind = runtime_id(runtime);
    let host = runtime_host(runtime);
    let (status, created_acc) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": account_id,
                "providerKind": kind,
                "label": format!("E2E {kind}"),
                "authMode": "api_key",
                "apiKey": format!("sk-e2e-{kind}-secret")
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_acc}");

    let (status, settings) = srv
        .send(
            "PATCH",
            "/api/settings",
            Some(&json!({
                "providers": {
                    "disabled": [],
                    "httpEndpointHosts": [host],
                    "allowlist": [{
                        "provider": kind,
                        "model": model,
                        "account": account_id
                    }]
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings}");

    let (status, created_bot) = srv
        .send(
            "POST",
            "/api/bots",
            Some(&json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": format!("Bot {kind}")
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{created_bot}");
    let binding_gen = created_bot["bot"]["bindingGeneration"]
        .as_i64()
        .or_else(|| created_bot["bindingGeneration"].as_i64())
        .unwrap_or(1);

    let (status, cache_hdr, budget_resp) = srv
        .send_with_headers(
            TEST_TOKEN,
            "PUT",
            &format!("/api/bots/{bot_id}/direct-api-budget"),
            Some(&json!({
                "capMicroUsd": cap_micro_usd,
                "active": true,
                "expectedRevision": 0
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{budget_resp}");
    assert_eq!(cache_hdr.as_deref(), Some("no-store"));

    let (status, saved_binding) = srv
        .send(
            "PUT",
            &format!("/api/bots/provider-bindings/{binding_id}"),
            Some(&json!({
                "harness": kind,
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{saved_binding}");

    let (status, switched) = srv
        .send(
            "PUT",
            &format!("/api/bots/{bot_id}/binding"),
            Some(&json!({
                "bindingId": binding_id,
                "expectedBindingGeneration": binding_gen
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{switched}");
    let next_gen = switched["bot"]["bindingGeneration"]
        .as_i64()
        .expect("next bindingGeneration");
    (model.to_string(), account_id.to_string(), next_gen)
}

async fn wait_for_assistant_terminal(
    db: &af_desk_db::DeskDb,
    message_id: &str,
) -> (String, String, Option<String>, String) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let row: (String, String, Option<String>, String) = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT phase, content, reason_code, COALESCE(tool_events_json, '[]') \
                     FROM bot_chat_messages WHERE message_id = ?1 LIMIT 1",
                    [message_id],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )?)
            })
            .expect("query assistant message");
        if matches!(row.0.as_str(), "done" | "failed") {
            return row;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for assistant message {message_id}: {row:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

#[tokio::test]
async fn direct_api_full_journey_all_three_runtimes() {
    for (runtime, retention) in [
        (DirectApiRuntime::AnthropicMessages, false),
        (DirectApiRuntime::OpenaiResponses, false),
        (DirectApiRuntime::OpenaiResponses, true),
        (DirectApiRuntime::GoogleGenerateContent, false),
    ] {
        let kind = runtime_id(runtime);
        let model = if retention {
            "gpt-5.6-luna"
        } else {
            runtime_model(runtime)
        };
        let bot_id = format!("bot-e2e-{kind}");
        let account_id = format!("acc-e2e-{kind}");
        let binding_id = format!("bind-e2e-{kind}");
        let mut tool = tool_call_payload(runtime, "call-1", "bot_status");
        let mut answer = final_text_payload(runtime, "tool-round-trip-ok");
        if retention {
            for payload in [&mut tool, &mut answer] {
                payload["usage"]["input_tokens_details"] = json!({
                    "cached_tokens": 20, "cache_write_tokens": 50,
                    "cache_write_tokens_details": {"ttl_30m_tokens": 30, "ttl_12h_tokens": 20}
                });
            }
        }
        let fake =
            FakeProviderServer::start(vec![FakeStep::Json(tool), FakeStep::Json(answer)]).await;
        let root_dir = temp_dir(&format!("journey-{kind}"));
        let srv = TestServer::start_at_root(root_dir, kind).await;
        configure_loopback_runtime(&srv, runtime, model, fake.addr, true);
        if retention {
            srv.state
                .direct_api
                .set_test_pricing(Arc::new(StaticDirectApiPricingCatalog::default_verified()));
        }

        let (status, snapshot) = srv.send("GET", "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        for other in [
            DirectApiRuntime::AnthropicMessages,
            DirectApiRuntime::OpenaiResponses,
            DirectApiRuntime::GoogleGenerateContent,
        ] {
            let cap_id = runtime_capability_id(other);
            let expected = if other == runtime {
                json!({ "state": "available" })
            } else {
                json!({ "state": "unavailable", "reason": "disabled" })
            };
            assert_eq!(
                snapshot["capabilities"]["items"][cap_id], expected,
                "{cap_id}"
            );
            assert!(snapshot["executionMatrix"].get(runtime_id(other)).is_none());
        }
        assert!(snapshot["executionMatrix"].get("claude").is_some());
        assert!(snapshot["executionMatrix"].get("codex").is_some());
        assert!(snapshot["executionMatrix"].get("agy").is_some());

        let mobile = srv.pair("mobile:standard").await;
        let (_, _, _) = setup_direct_bot_with_model(
            &srv,
            runtime,
            1_000_000,
            &bot_id,
            &account_id,
            &binding_id,
            model,
        )
        .await;

        let (status, mobile_budget) = srv
            .send_with(
                &mobile,
                "GET",
                &format!("/api/bots/{bot_id}/direct-api-budget"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{mobile_budget}");
        assert_eq!(mobile_budget["error"]["code"], "owner_required");

        for forbidden_field in ["endpoint", "adapter", "vaultRef"] {
            let mut bad = json!({
                "harness": kind,
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref"
            });
            bad[forbidden_field] = Value::Null;
            let (status, bad_resp) = srv
                .send(
                    "PUT",
                    &format!("/api/bots/provider-bindings/{binding_id}-bad"),
                    Some(&bad),
                )
                .await;
            assert_eq!(
                status,
                StatusCode::BAD_REQUEST,
                "{forbidden_field}: {bad_resp}"
            );
        }

        let (status, eval) = srv
            .send(
                "POST",
                "/api/policy/evaluate",
                Some(&json!({
                    "provider": kind,
                    "surface": "bot",
                    "model": model,
                    "accountId": account_id
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{eval}");
        assert_eq!(eval["allowed"], true, "{eval}");

        let (status, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({
                    "content": "check bot status",
                    "clientMessageId": format!("cm-{kind}-1")
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant messageId")
            .to_string();

        let (phase, content, reason, tool_events_json) =
            wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "done", "{kind}: {content} ({reason:?})");
        assert_eq!(content, "tool-round-trip-ok");
        assert!(
            tool_events_json.contains("bot_status"),
            "{tool_events_json}"
        );
        assert_eq!(fake.hits(), 2, "{kind}");
        for (uri, _) in fake.recorded() {
            assert!(!uri.contains("?key="), "{kind}: leaked query key in {uri}");
        }

        let call0 = srv
            .db()
            .direct_api_call(&DirectApiCallId {
                bot_id: bot_id.clone(),
                turn_id: msg_id.clone(),
                call_index: 0,
            })
            .expect("load call 0")
            .expect("call 0 exists");
        let call1 = srv
            .db()
            .direct_api_call(&DirectApiCallId {
                bot_id: bot_id.clone(),
                turn_id: msg_id.clone(),
                call_index: 1,
            })
            .expect("load call 1")
            .expect("call 1 exists");
        assert_eq!(call0.status, DirectApiCallStatus::Settled);
        assert_eq!(call1.status, DirectApiCallStatus::Settled);
        let settled_total = call0.actual_micro_usd.unwrap() + call1.actual_micro_usd.unwrap();
        assert!(settled_total > 0);
        if retention {
            assert_eq!(call0.actual_micro_usd, Some(48));
            assert_eq!(call1.actual_micro_usd, Some(64));
            assert_eq!(call0.cache_write_tokens, Some(50));
        }

        let (status, replay) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({
                    "content": "check bot status",
                    "clientMessageId": format!("cm-{kind}-1")
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{replay}");
        assert_eq!(replay["duplicate"], true, "{replay}");
        assert_eq!(fake.hits(), 2, "replay must issue 0 new provider requests");

        let persisted_root = srv.shutdown_keep_files();
        let restarted = TestServer::start_at_root(persisted_root, &format!("{kind}-restart")).await;
        let (status, cache_hdr, budget_after) = restarted
            .send_with_headers(
                TEST_TOKEN,
                "GET",
                &format!("/api/bots/{bot_id}/direct-api-budget"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{budget_after}");
        assert_eq!(cache_hdr.as_deref(), Some("no-store"));
        assert_eq!(budget_after["settledMicroUsd"], json!(settled_total));
        assert_eq!(budget_after["reservedMicroUsd"], json!(0));
        let owner_ledger_rows: i64 = restarted
            .db()
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM usage_ledger \
                     WHERE source = 'direct_api' AND initiator_kind = 'owner' \
                     AND provider = ?1 AND account_id = ?2",
                    af_desk_db::rusqlite::params![kind, account_id],
                    |r| r.get(0),
                )?)
            })
            .expect("count direct_api usage_ledger rows");
        assert_eq!(owner_ledger_rows, 2, "{kind}");
        let secret_needle = format!("sk-e2e-{kind}-secret");
        let leaked_in_db: bool = restarted
            .db()
            .with_conn(|conn| {
                for sql in [
                    "SELECT COUNT(*) FROM direct_api_call_reservations WHERE \
                     bot_id || turn_id || runtime || model || account_id LIKE ?1",
                    "SELECT COUNT(*) FROM usage_ledger WHERE \
                     session_id || turn_id || provider || model || COALESCE(account_id, '') LIKE ?1",
                ] {
                    let count: i64 =
                        conn.query_row(sql, [format!("%{secret_needle}%")], |r| r.get(0))?;
                    if count > 0 {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
            .expect("scan db for key");
        assert!(!leaked_in_db, "{kind}: secret leaked into DB");
        restarted.shutdown();
    }
}

#[tokio::test]
async fn direct_api_mid_turn_refusals_stop_with_zero_follow_up_http() {
    for runtime in RUNTIMES {
        let kind = runtime_id(runtime);
        let model = runtime_model(runtime);
        let host = runtime_host(runtime);

        let cases = [
            "key_rotation",
            "account_delete",
            "same_id_reregister",
            "switch_binding_installed",
            "account_delete_answer_wins",
            "same_id_reregister_answer_wins",
            "switch_binding_installed_answer_wins",
            "answer_then_rebind",
            "estop_on",
            "estop_on_off",
            "bot_paused",
            "account_disabled",
            "host_removed",
            "model_removed",
            "runtime_disabled",
            "budget_exceeded",
            "vault_failed",
        ];

        for case in cases {
            let entered = Arc::new(Notify::new());
            let proceed = Arc::new(Notify::new());
            let fake = FakeProviderServer::start(vec![
                FakeStep::GatedJson {
                    body: tool_call_payload(runtime, "call-1", "bot_status"),
                    entered: Arc::clone(&entered),
                    proceed: Arc::clone(&proceed),
                },
                FakeStep::Json(final_text_payload(runtime, "must-never-arrive")),
            ])
            .await;
            let root_dir = temp_dir(&format!("refuse-{case}"));
            let srv = TestServer::start_at_root(root_dir, case).await;
            configure_loopback_runtime(&srv, runtime, model, fake.addr, false);
            let slug = case.replace('_', "-");
            let bot_id = format!("bot-r-{slug}");
            let account_id = format!("acc-r-{slug}");
            let binding_id = format!("bind-r-{slug}");
            let (_, _, binding_gen) =
                setup_direct_bot(&srv, runtime, 1_000_000, &bot_id, &account_id, &binding_id).await;

            let (status, sent) = srv
                .send(
                    "POST",
                    &format!("/api/bots/{bot_id}/messages"),
                    Some(
                        &json!({ "content": "run tool", "clientMessageId": format!("cm-{case}") }),
                    ),
                )
                .await;
            assert_eq!(status, StatusCode::CREATED, "{case}: {sent}");
            let msg_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("msg id")
                .to_string();

            entered.notified().await;
            let rebind_case = case.strip_suffix("_answer_wins");
            if rebind_case.is_some() {
                srv.db()
                    .with_conn(|conn| {
                        Ok(conn.execute_batch(
                            "CREATE TRIGGER hide_rebind_from_poller AFTER UPDATE OF policy_epoch ON bots \
                             WHEN NEW.policy_epoch <> OLD.policy_epoch \
                             BEGIN UPDATE bots SET policy_epoch = OLD.policy_epoch WHERE bot_id = OLD.bot_id; END;",
                        )?)
                    })
                    .expect("hide rebind from poller");
            }
            match rebind_case.unwrap_or(case) {
                "key_rotation" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            &format!("/api/provider-accounts/{account_id}"),
                            Some(&json!({ "apiKey": "sk-rotated-key" })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "account_delete" => {
                    let (st, r) = srv
                        .send(
                            "DELETE",
                            &format!("/api/provider-accounts/{account_id}"),
                            None,
                        )
                        .await;
                    assert_ne!(
                        st,
                        StatusCode::OK,
                        "bound account delete must not succeed silently: {r}"
                    );
                    let (st, r) = srv
                        .send(
                            "PUT",
                            "/api/bots/provider-bindings/bind-inst-del",
                            Some(&json!({
                                "harness": "codex",
                                "model": "gpt-5",
                                "authMode": "host_cli_login"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/{bot_id}/binding"),
                            Some(&json!({
                                "bindingId": "bind-inst-del",
                                "expectedBindingGeneration": binding_gen
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    srv.db()
                        .with_conn(|conn| {
                            conn.execute(
                                "DELETE FROM provider_bindings WHERE binding_id = ?1",
                                [&binding_id],
                            )?;
                            Ok(())
                        })
                        .expect("remove binding row");
                    let (st, r) = srv
                        .send(
                            "DELETE",
                            &format!("/api/provider-accounts/{account_id}"),
                            None,
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "same_id_reregister" => {
                    let (st, r) = srv
                        .send(
                            "PUT",
                            "/api/bots/provider-bindings/bind-inst-rereg",
                            Some(&json!({
                                "harness": "codex",
                                "model": "gpt-5",
                                "authMode": "host_cli_login"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/{bot_id}/binding"),
                            Some(&json!({
                                "bindingId": "bind-inst-rereg",
                                "expectedBindingGeneration": binding_gen
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let next_gen = r["bot"]["bindingGeneration"].as_i64().expect("next gen");
                    srv.db()
                        .with_conn(|conn| {
                            conn.execute(
                                "DELETE FROM provider_bindings WHERE binding_id = ?1",
                                [&binding_id],
                            )?;
                            Ok(())
                        })
                        .expect("remove binding row");
                    let (st, r) = srv
                        .send(
                            "DELETE",
                            &format!("/api/provider-accounts/{account_id}"),
                            None,
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "POST",
                            "/api/provider-accounts",
                            Some(&json!({
                                "id": account_id,
                                "providerKind": kind,
                                "label": "Rereg",
                                "authMode": "api_key",
                                "apiKey": "sk-reregistered"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::CREATED, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/provider-bindings/{binding_id}"),
                            Some(&json!({
                                "harness": kind,
                                "accountId": account_id,
                                "model": model,
                                "authMode": "vault_ref"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/{bot_id}/binding"),
                            Some(&json!({
                                "bindingId": binding_id,
                                "expectedBindingGeneration": next_gen
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "switch_binding_installed" => {
                    let (st, r) = srv
                        .send(
                            "PUT",
                            "/api/bots/provider-bindings/bind-inst-switch",
                            Some(&json!({
                                "harness": "codex",
                                "model": "gpt-5",
                                "authMode": "host_cli_login"
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/{bot_id}/binding"),
                            Some(&json!({
                                "bindingId": "bind-inst-switch",
                                "expectedBindingGeneration": binding_gen
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "answer_then_rebind" => {
                    srv.db()
                        .with_conn(|conn| {
                            Ok(conn.execute_batch(
                                "CREATE TRIGGER rebind_after_answer AFTER UPDATE OF status \
                                 ON direct_api_call_reservations WHEN NEW.status = 'SETTLED' \
                                 BEGIN UPDATE bots SET policy_epoch = policy_epoch + 1, \
                                 binding_generation = binding_generation + 1 WHERE bot_id = NEW.bot_id; END;",
                            )?)
                        })
                        .expect("rebind after answer");
                }
                "estop_on" => {
                    let (st, r) = srv
                        .send("POST", "/api/bots/estop", Some(&json!({ "active": true })))
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "estop_on_off" => {
                    let (st, r) = srv
                        .send("POST", "/api/bots/estop", Some(&json!({ "active": true })))
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                    let (st, r) = srv
                        .send("POST", "/api/bots/estop", Some(&json!({ "active": false })))
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "bot_paused" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            &format!("/api/bots/{bot_id}"),
                            Some(&json!({ "state": "paused" })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "account_disabled" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            &format!("/api/provider-accounts/{account_id}"),
                            Some(&json!({ "enabled": false })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "host_removed" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            "/api/settings",
                            Some(&json!({ "providers": { "httpEndpointHosts": [] } })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "model_removed" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            "/api/settings",
                            Some(&json!({
                                "providers": {
                                    "httpEndpointHosts": [host],
                                    "allowlist": [{
                                        "provider": kind,
                                        "model": "other-model-only",
                                        "account": account_id
                                    }]
                                }
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "runtime_disabled" => {
                    let (st, r) = srv
                        .send(
                            "PATCH",
                            "/api/settings",
                            Some(&json!({ "providers": { "disabled": [kind] } })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "budget_exceeded" => {
                    let (st, r) = srv
                        .send(
                            "PUT",
                            &format!("/api/bots/{bot_id}/direct-api-budget"),
                            Some(&json!({
                                "capMicroUsd": 4000,
                                "active": true,
                                "expectedRevision": 1
                            })),
                        )
                        .await;
                    assert_eq!(st, StatusCode::OK, "{case}: {r}");
                }
                "vault_failed" => {
                    srv.state.direct_api.set_test_vault_accessible(Some(false));
                }
                _ => unreachable!(),
            }
            if matches!(
                case,
                "account_delete" | "same_id_reregister" | "switch_binding_installed"
            ) {
                wait_for_assistant_terminal(&srv.db(), &msg_id).await;
            }
            proceed.notify_one();

            let (phase, _content, reason, _) =
                wait_for_assistant_terminal(&srv.db(), &msg_id).await;
            assert_eq!(phase, "failed", "{case} must fail");
            let reason_str = reason.unwrap_or_default();
            let expected_codes: &[&str] = match case {
                "key_rotation" => &["binding_changed"],
                "account_delete" | "same_id_reregister" | "switch_binding_installed" => {
                    &["bot_not_active"]
                }
                "account_delete_answer_wins"
                | "same_id_reregister_answer_wins"
                | "switch_binding_installed_answer_wins" => &["binding_changed"],
                "answer_then_rebind" => &["bot_not_active"],
                "estop_on" => &["estop_active", "direct_api_cancelled"],
                "estop_on_off" => &["estop_active", "binding_changed", "direct_api_cancelled"],
                "bot_paused" => &["scope_paused", "direct_api_cancelled"],
                "account_disabled" => &["binding_changed"],
                "host_removed" => &["direct_api_host_not_allowed"],
                "model_removed" => &["model_not_allowed"],
                "runtime_disabled" => &["provider_disabled"],
                "budget_exceeded" => &["direct_api_budget_exceeded"],
                "vault_failed" => &["capability_unavailable"],
                _ => unreachable!(),
            };
            assert!(
                expected_codes.contains(&reason_str.as_str()),
                "{case}: got reason '{reason_str}', expected one of {expected_codes:?}"
            );
            assert_eq!(
                fake.hits(),
                1,
                "{case}: must send 0 follow-up HTTP requests"
            );
            srv.shutdown();
        }

        let non_owner_fake =
            FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(runtime, "never"))])
                .await;
        let srv = TestServer::start_at_root(temp_dir("refuse-non-owner"), "non-owner").await;
        configure_loopback_runtime(&srv, runtime, model, non_owner_fake.addr, false);
        let mobile = srv.pair("mobile:standard").await;
        let (bot_id, account_id, binding_id) = ("bot-non-owner", "acc-non-owner", "bind-non-owner");
        setup_direct_bot(&srv, runtime, 1_000_000, bot_id, account_id, binding_id).await;
        let (st, resp) = srv
            .send_with(
                &mobile,
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "hi" })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
        assert_eq!(resp["error"]["code"], "direct_api_owner_only_required");
        let (st, resp) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "auto", "originClass": "automation" })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
        assert_eq!(resp["error"]["code"], "direct_api_owner_only_required");
        assert_eq!(non_owner_fake.hits(), 0);
        srv.shutdown();

        let drop_fake = FakeProviderServer::start(vec![FakeStep::DropConnection]).await;
        let srv = TestServer::start_at_root(temp_dir("refuse-drop"), "drop").await;
        configure_loopback_runtime(&srv, runtime, model, drop_fake.addr, false);
        let (bot_id, account_id, binding_id) = ("bot-drop", "acc-drop", "bind-drop");
        setup_direct_bot(&srv, runtime, 1_000_000, bot_id, account_id, binding_id).await;
        let (st, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "drop me", "clientMessageId": "cm-drop" })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let (phase, _, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "failed");
        assert_eq!(reason.as_deref(), Some("direct_api_transport_error"));
        let rec = srv
            .db()
            .direct_api_call(&DirectApiCallId {
                bot_id: bot_id.to_string(),
                turn_id: msg_id,
                call_index: 0,
            })
            .expect("load call")
            .expect("call row");
        assert_eq!(rec.status, DirectApiCallStatus::UnknownOutcome);
        assert_eq!(drop_fake.hits(), 1);
        srv.shutdown();
    }
}

#[tokio::test]
async fn direct_api_stop_watch_reason_reaches_the_failed_turn() {
    let runtime = DirectApiRuntime::OpenaiResponses;
    let model = runtime_model(runtime);

    for (case, expected) in [
        ("switch_binding_installed", "bot_not_active"),
        ("estop_on", "estop_active"),
        ("owner_stop", "direct_api_cancelled"),
    ] {
        let entered = Arc::new(Notify::new());
        let proceed = Arc::new(Notify::new());
        let fake = FakeProviderServer::start(vec![
            FakeStep::GatedJson {
                body: tool_call_payload(runtime, "call-1", "bot_status"),
                entered: Arc::clone(&entered),
                proceed: Arc::clone(&proceed),
            },
            FakeStep::Json(final_text_payload(runtime, "must-never-arrive")),
        ])
        .await;
        let srv = TestServer::start_at_root(temp_dir(&format!("watch-{case}")), case).await;
        configure_loopback_runtime(&srv, runtime, model, fake.addr, false);
        let slug = case.replace('_', "-");
        let bot_id = format!("bot-w-{slug}");
        let account_id = format!("acc-w-{slug}");
        let binding_id = format!("bind-w-{slug}");
        let (_, _, binding_gen) =
            setup_direct_bot(&srv, runtime, 1_000_000, &bot_id, &account_id, &binding_id).await;

        let (status, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "run tool", "clientMessageId": format!("cm-{case}") })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{case}: {sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();

        entered.notified().await;
        match case {
            "switch_binding_installed" => {
                let (st, r) = srv
                    .send(
                        "PUT",
                        "/api/bots/provider-bindings/bind-inst-watch",
                        Some(&json!({
                            "harness": "codex",
                            "model": "gpt-5",
                            "authMode": "host_cli_login"
                        })),
                    )
                    .await;
                assert_eq!(st, StatusCode::OK, "{case}: {r}");
                let (st, r) = srv
                    .send(
                        "PUT",
                        &format!("/api/bots/{bot_id}/binding"),
                        Some(&json!({
                            "bindingId": "bind-inst-watch",
                            "expectedBindingGeneration": binding_gen
                        })),
                    )
                    .await;
                assert_eq!(st, StatusCode::OK, "{case}: {r}");
            }
            "estop_on" => {
                let (st, r) = srv
                    .send("POST", "/api/bots/estop", Some(&json!({ "active": true })))
                    .await;
                assert_eq!(st, StatusCode::OK, "{case}: {r}");
            }
            "owner_stop" => {
                let conversation_id: String = srv
                    .db()
                    .with_conn(|conn| {
                        Ok(conn.query_row(
                            "SELECT conversation_id FROM bot_chat_messages WHERE message_id = ?1",
                            [&msg_id],
                            |row| row.get(0),
                        )?)
                    })
                    .expect("conversation id");
                let (st, r) = srv
                    .send(
                        "POST",
                        &format!("/api/bots/{bot_id}/conversations/{conversation_id}/stop"),
                        None,
                    )
                    .await;
                assert_eq!(st, StatusCode::OK, "{case}: {r}");
            }
            _ => unreachable!(),
        }

        let (phase, _content, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "failed", "{case} must fail");
        assert_eq!(reason.as_deref(), Some(expected), "{case}");
        assert_eq!(
            fake.hits(),
            1,
            "{case}: must send 0 follow-up HTTP requests"
        );
        proceed.notify_one();
        srv.shutdown();
    }
}

#[tokio::test]
async fn direct_api_rejects_unknown_and_duplicate_tool_calls_without_follow_up_http() {
    for runtime in RUNTIMES {
        let model = runtime_model(runtime);
        for (label, payload, expected_code) in [
            (
                "unknown",
                tool_call_payload(runtime, "tc-u", "shell_exec"),
                "unknown_tool",
            ),
            (
                "dup",
                duplicate_tool_call_payload(runtime, "tc-dup"),
                "duplicate_tool_call_id",
            ),
        ] {
            let fake = FakeProviderServer::start(vec![
                FakeStep::Json(payload),
                FakeStep::Json(final_text_payload(runtime, "never")),
            ])
            .await;
            let srv = TestServer::start_at_root(temp_dir(&format!("tool-{label}")), label).await;
            configure_loopback_runtime(&srv, runtime, model, fake.addr, false);
            let bot_id = format!("bot-t-{label}");
            let account_id = format!("acc-t-{label}");
            let binding_id = format!("bind-t-{label}");
            setup_direct_bot(&srv, runtime, 1_000_000, &bot_id, &account_id, &binding_id).await;
            let (st, sent) = srv
                .send(
                    "POST",
                    &format!("/api/bots/{bot_id}/messages"),
                    Some(&json!({ "content": "tool", "clientMessageId": format!("cm-t-{label}") })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{sent}");
            let msg_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("msg id")
                .to_string();
            let (phase, _, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
            assert_eq!(phase, "failed");
            assert_eq!(reason.as_deref(), Some(expected_code));
            assert_eq!(fake.hits(), 1);
            assert!(!fake.recorded().is_empty());
            srv.shutdown();
        }
    }
}

#[tokio::test]
async fn direct_api_truncated_or_refused_responses_are_not_saved_as_answers() {
    for runtime in RUNTIMES {
        let kind = runtime_id(runtime);
        for (label, payload, expected_code, expected_prefix) in [
            (
                "cut",
                unfinished_payload(runtime, false),
                "direct_api_response_incomplete",
                "응답이 끝나지 않음",
            ),
            (
                "refused",
                unfinished_payload(runtime, true),
                "direct_api_response_refused",
                "응답이 거절됨",
            ),
            (
                "empty",
                final_text_payload(runtime, "   "),
                "direct_api_response_empty",
                "답이 비어 있음",
            ),
        ] {
            let fake = FakeProviderServer::start(vec![
                FakeStep::Json(payload),
                FakeStep::Json(final_text_payload(runtime, "never")),
            ])
            .await;
            let srv =
                TestServer::start_at_root(temp_dir(&format!("unfinished-{label}")), label).await;
            configure_loopback_runtime(&srv, runtime, runtime_model(runtime), fake.addr, false);
            let bot_id = format!("bot-u-{label}");
            let account_id = format!("acc-u-{label}");
            let binding_id = format!("bind-u-{label}");
            setup_direct_bot(&srv, runtime, 1_000_000, &bot_id, &account_id, &binding_id).await;
            let (st, sent) = srv
                .send(
                    "POST",
                    &format!("/api/bots/{bot_id}/messages"),
                    Some(&json!({ "content": "hi", "clientMessageId": format!("cm-u-{label}") })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{kind} {label}: {sent}");
            let msg_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("msg id")
                .to_string();
            let (phase, content, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
            assert_eq!(phase, "failed", "{kind} {label}");
            assert_eq!(reason.as_deref(), Some(expected_code), "{kind} {label}");
            assert!(
                content.starts_with(&format!("실행 실패 · {expected_prefix}")),
                "{kind} {label}: {content}"
            );
            assert!(
                !content.contains("half-an-answer"),
                "{kind} {label}: {content}"
            );
            assert_eq!(fake.hits(), 1, "{kind} {label}");
            srv.shutdown();
        }
    }
}

#[tokio::test]
async fn direct_api_effort_is_rejected_with_a_reason_before_anything_is_saved() {
    for runtime in RUNTIMES {
        let kind = runtime_id(runtime);
        let fake =
            FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(runtime, "answer"))])
                .await;
        let srv = TestServer::start_at_root(temp_dir("effort"), "effort").await;
        configure_loopback_runtime(&srv, runtime, runtime_model(runtime), fake.addr, false);
        let (bot_id, account_id, binding_id) = ("bot-effort", "acc-effort", "bind-effort");
        setup_direct_bot(&srv, runtime, 1_000_000, bot_id, account_id, binding_id).await;
        let (st, resp) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "hi", "effort": "high", "clientMessageId": "cm-effort" })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{kind}: {resp}");
        assert_eq!(
            resp["error"]["code"], "direct_api_effort_unsupported",
            "{kind}: {resp}"
        );
        let saved: i64 = srv
            .db()
            .with_conn(|conn| {
                Ok(conn.query_row("SELECT COUNT(*) FROM bot_chat_messages", [], |r| r.get(0))?)
            })
            .expect("count messages");
        assert_eq!(saved, 0, "{kind}");
        assert_eq!(fake.hits(), 0, "{kind}");
        let (st, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "hi", "effort": null, "clientMessageId": "cm-plain" })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{kind}: {sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let (phase, ..) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "done", "{kind}");
        srv.shutdown();
    }
}

#[test]
fn cli_provider_resolution_regression_and_retired_gemini_rejected() {
    let dir = temp_dir("cli-regression");
    let db = af_desk_db::DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    for harness in ["claude", "codex", "agy"] {
        let bot_id = format!("bot-{harness}");
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": harness,
            "agentHarness": harness
        }))
        .expect("create bot");
        let (resolved, _, _) = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, &bot_id)
            .expect("installed provider resolves");
        assert_eq!(resolved, harness);
    }
    db.create_bot(&json!({
        "botId": "bot-gemini",
        "slug": "bot-gemini",
        "displayName": "gemini",
        "agentHarness": "gemini"
    }))
    .expect("create gemini bot");
    let err = af_desk_server::bot_chat_runner::resolve_bot_provider(&db, "bot-gemini")
        .expect_err("retired gemini must stay rejected");
    assert_eq!(db_code(&err), "unknown_provider");
    let _ = fs::remove_dir_all(&dir);
}

#[tokio::test]
async fn direct_api_binding_rejects_missing_or_mismatched_vault_key() {
    let srv = TestServer::start("vault-reg-check", |_| {}).await;
    let runtime = DirectApiRuntime::OpenaiResponses;
    let kind = runtime_id(runtime);
    let model = runtime_model(runtime);
    let host = runtime_host(runtime);
    let catalog: StaticDirectApiPricingCatalog = [(runtime, model.to_string(), e2e_rates())]
        .into_iter()
        .collect();
    srv.state.direct_api.set_test_pricing(Arc::new(catalog));
    srv.state.direct_api.set_test_runtime_enabled(runtime, true);
    let account_id = "acc-vault-mismatch";
    let (status, acc) = srv
        .send(
            "POST",
            "/api/provider-accounts",
            Some(&json!({
                "id": account_id,
                "providerKind": kind,
                "label": "Vault Check",
                "authMode": "api_key",
                "apiKey": "sk-initial-key"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{acc}");
    let (status, settings) = srv
        .send(
            "PATCH",
            "/api/settings",
            Some(&json!({
                "providers": {
                    "disabled": [],
                    "httpEndpointHosts": [host],
                    "allowlist": [{
                        "provider": kind,
                        "model": model,
                        "account": account_id
                    }]
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings}");

    let data_dir = srv.root_dir.join("data");
    let key_file =
        af_vault::keychain_file::KeychainOnlyFile::new(&data_dir, srv.state.direct_api.keystore());
    key_file
        .put(
            &format!("provider.{account_id}.apiKey"),
            "sk-mismatched",
            "wrong-registration-id",
        )
        .expect("overwrite with mismatched registration");

    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-vault-mismatch",
            Some(&json!({
                "harness": kind,
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");
    assert!(
        srv.bindings()
            .await
            .iter()
            .all(|b| b["bindingId"] != "bind-vault-mismatch")
    );

    key_file
        .remove(&format!("provider.{account_id}.apiKey"))
        .expect("remove vault key");
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-vault-missing",
            Some(&json!({
                "harness": kind,
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "account_unavailable", "{resp}");
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-vault-default-model",
            Some(&json!({
                "harness": kind,
                "accountId": account_id,
                "model": "default",
                "authMode": "vault_ref"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["error"]["code"], "direct_model_required", "{resp}");
    let (status, resp) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-vault-bad-shape",
            Some(&json!({
                "harness": kind,
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref",
                "endpoint": Value::Null
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(
        resp["error"]["code"], "direct_api_binding_invalid",
        "{resp}"
    );

    let save = async |account: &str, model: &str| {
        let (status, resp) = srv
            .send(
                "PUT",
                "/api/bots/provider-bindings/bind-vault-order",
                Some(&json!({
                    "harness": kind,
                    "accountId": account,
                    "model": model,
                    "authMode": "vault_ref"
                })),
            )
            .await;
        (status.as_u16(), resp["error"]["code"].clone())
    };
    assert_eq!(
        save("acc-not-registered", "gpt-unpriced").await,
        (404, json!("provider_account_not_found"))
    );
    assert_eq!(
        save(account_id, "gpt-unpriced").await,
        (409, json!("account_unavailable")),
        "a missing key is reported before a missing price"
    );
    let patch_hosts = async |hosts: Value| {
        let (status, resp) = srv
            .send(
                "PATCH",
                "/api/settings",
                Some(&json!({ "providers": { "httpEndpointHosts": hosts } })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{resp}");
    };
    patch_hosts(json!([])).await;
    assert_eq!(
        save(account_id, model).await,
        (409, json!("direct_api_host_not_allowed")),
        "the fixed host is checked before the key"
    );
    patch_hosts(json!([host])).await;
    srv.db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET enabled = 0 WHERE id = ?1",
                [account_id],
            )?;
            Ok(())
        })
        .expect("disable account");
    assert_eq!(
        save(account_id, model).await,
        (400, json!("direct_api_binding_invalid")),
        "a disabled account is a request error, not account_unavailable"
    );
    assert!(srv.bindings().await.iter().all(|b| {
        !b["bindingId"]
            .as_str()
            .is_some_and(|id| id.starts_with("bind-vault-"))
    }));
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_rejects_provider_override_model_and_subscription_conflicts() {
    let fake = FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(
        DirectApiRuntime::OpenaiResponses,
        "never",
    ))])
    .await;
    let runtime = DirectApiRuntime::OpenaiResponses;
    let kind = runtime_id(runtime);
    let model = runtime_model(runtime);
    let srv = TestServer::start_at_root(temp_dir("override-conflict"), "override-conflict").await;
    configure_loopback_runtime(&srv, runtime, model, fake.addr, false);
    let (bot_id, account_id, binding_id) = ("bot-ov-conf", "acc-ov-conf", "bind-ov-conf");
    setup_direct_bot(&srv, runtime, 1_000_000, bot_id, account_id, binding_id).await;

    let (status, resp) = srv
        .send(
            "POST",
            &format!("/api/bots/{bot_id}/messages"),
            Some(&json!({
                "content": "override installed",
                "modelSelection": {
                    "provider": "claude",
                    "model": "claude-sonnet-4-5"
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{resp}");
    assert_eq!(
        resp["error"]["code"], "binding_selection_conflict",
        "{resp}"
    );

    let (status, resp) = srv
        .send(
            "POST",
            &format!("/api/bots/{bot_id}/messages"),
            Some(&json!({
                "content": "override model",
                "modelSelection": {
                    "provider": kind,
                    "model": "other-model"
                }
            })),
        )
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{resp}");
    assert_eq!(resp["error"]["code"], "unknown_provider", "{resp}");

    let rejection = af_desk_server::bot_chat_runner::bot_turn_provider_rejection(
        &srv.db(),
        bot_id,
        Some("claude"),
        af_desk_server::providers::BotTurnContext::Direct,
        None,
    )
    .expect("precheck");
    assert!(
        matches!(
            rejection,
            Some(af_desk_server::providers::ProviderError::CapabilityUnavailable { .. })
        ),
        "expected capability rejection without live probe, got {rejection:?}"
    );
    assert_eq!(fake.hits(), 0);
    srv.shutdown();
}

#[tokio::test]
async fn policy_evaluate_denies_non_owner_actor_for_direct_api() {
    let srv = TestServer::start("policy-non-owner", |_| {}).await;
    srv.state
        .direct_api
        .set_test_runtime_enabled(DirectApiRuntime::OpenaiResponses, false);
    let mobile = srv.pair("mobile:standard").await;
    let (status, resp) = srv
        .send_with(
            &mobile,
            "POST",
            "/api/policy/evaluate",
            Some(&json!({
                "provider": "openai-responses",
                "surface": "bot",
                "model": "gpt-5",
                "accountId": "acc-x"
            })),
        )
        .await;
    assert_capability_unavailable(status, &resp, "policy evaluate while unapproved");
    srv.state
        .direct_api
        .set_test_runtime_enabled(DirectApiRuntime::OpenaiResponses, true);
    let (status, resp) = srv
        .send_with(
            &mobile,
            "POST",
            "/api/policy/evaluate",
            Some(&json!({
                "provider": "openai-responses",
                "surface": "bot",
                "model": "gpt-5",
                "accountId": "acc-x"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{resp}");
    assert_eq!(resp["allowed"], false, "{resp}");
    assert_eq!(resp["code"], "direct_api_owner_only_required", "{resp}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_binding_policy_snapshot_and_execution_agree_on_pricing() {
    let fake = FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(
        DirectApiRuntime::OpenaiResponses,
        "never",
    ))])
    .await;
    let srv = TestServer::start_at_root(temp_dir("pricing-agree"), "pricing-agree").await;
    let transport = LoopbackDirectApiTransport::for_loopback(
        fake.addr,
        Duration::from_secs(5),
        Duration::from_secs(10),
    )
    .expect("loopback transport");
    srv.state.direct_api.set_test_transport(Arc::new(transport));
    srv.state
        .direct_api
        .set_test_pricing(Arc::new(StaticDirectApiPricingCatalog::default_verified()));
    for rt in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        srv.state.direct_api.set_test_runtime_enabled(rt, true);
    }

    let (st, snap_init) = srv.send("GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_init}");
    assert_eq!(
        snap_init["capabilities"]["items"]["providers.anthropic_messages"],
        json!({ "state": "available" })
    );
    let (st, anth_bind) = srv
        .send(
            "PUT",
            "/api/bots/provider-bindings/bind-pa-anth-empty",
            Some(&json!({
                "harness": "anthropic-messages",
                "accountId": "acc-pa-anth",
                "model": "claude-sonnet-4-5",
                "authMode": "vault_ref"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{anth_bind}");
    assert_eq!(
        anth_bind["error"]["code"], "provider_account_not_found",
        "{anth_bind}"
    );

    let mut hosts = Vec::new();
    let mut allowlist = Vec::new();
    for (runtime, account_id, unpriced_model, cataloged_model) in [
        (
            DirectApiRuntime::AnthropicMessages,
            "acc-pa-anth",
            "claude-sonnet-4-5",
            "claude-haiku-4-5",
        ),
        (
            DirectApiRuntime::OpenaiResponses,
            "acc-pa-oai",
            "gpt-4.1",
            "gpt-5",
        ),
        (
            DirectApiRuntime::GoogleGenerateContent,
            "acc-pa-goog",
            "gemini-2.5-pro",
            "gemini-3.5-flash-lite",
        ),
    ] {
        let kind = runtime_id(runtime);
        let host = runtime_host(runtime);
        hosts.push(host);
        allowlist.push(json!({ "provider": kind, "model": unpriced_model, "account": account_id }));
        allowlist
            .push(json!({ "provider": kind, "model": cataloged_model, "account": account_id }));
        let (st, created) = srv
            .send(
                "POST",
                "/api/provider-accounts",
                Some(&json!({
                    "id": account_id,
                    "providerKind": kind,
                    "label": format!("Pricing {kind}"),
                    "authMode": "api_key",
                    "apiKey": format!("sk-pa-{kind}-secret")
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        let (st, settings) = srv
            .send(
                "PATCH",
                "/api/settings",
                Some(&json!({
                    "providers": {
                        "disabled": [],
                        "httpEndpointHosts": hosts,
                        "allowlist": allowlist
                    }
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{settings}");

        let bad_binding_id = format!("bind-pa-bad-{account_id}");
        let (st, bad_bind) = srv
            .send(
                "PUT",
                &format!("/api/bots/provider-bindings/{bad_binding_id}"),
                Some(&json!({
                    "harness": kind,
                    "accountId": account_id,
                    "model": unpriced_model,
                    "authMode": "vault_ref"
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::SERVICE_UNAVAILABLE,
            "{kind}/{unpriced_model}: {bad_bind}"
        );
        assert_eq!(
            bad_bind["error"]["code"], "direct_api_pricing_unavailable",
            "{kind}/{unpriced_model}: {bad_bind}"
        );
        assert!(
            srv.bindings()
                .await
                .iter()
                .all(|b| b["bindingId"] != bad_binding_id)
        );

        let (st, bad_eval) = srv
            .send(
                "POST",
                "/api/policy/evaluate",
                Some(&json!({
                    "provider": kind,
                    "surface": "bot",
                    "model": unpriced_model,
                    "accountId": account_id
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{kind}/{unpriced_model}: {bad_eval}");
        assert_eq!(bad_eval["allowed"], false, "{bad_eval}");
        assert_eq!(
            bad_eval["code"], "direct_api_pricing_unavailable",
            "{bad_eval}"
        );

        let (st, ok_bind) = srv
            .send(
                "PUT",
                &format!("/api/bots/provider-bindings/bind-pa-ok-{account_id}"),
                Some(&json!({
                    "harness": kind,
                    "accountId": account_id,
                    "model": cataloged_model,
                    "authMode": "vault_ref"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{kind}/{cataloged_model}: {ok_bind}");

        let (st, ok_eval) = srv
            .send(
                "POST",
                "/api/policy/evaluate",
                Some(&json!({
                    "provider": kind,
                    "surface": "bot",
                    "model": cataloged_model,
                    "accountId": account_id
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{kind}/{cataloged_model}: {ok_eval}");
        assert_eq!(ok_eval["allowed"], true, "{ok_eval}");
    }

    let bot_id = "bot-pa-exec";
    let (st, created_bot) = srv
        .send(
            "POST",
            "/api/bots",
            Some(&json!({
                "botId": bot_id,
                "slug": bot_id,
                "displayName": "Pricing Exec Bot"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created_bot}");
    let binding_gen = created_bot["bot"]["bindingGeneration"]
        .as_i64()
        .unwrap_or(1);
    let (st, _) = srv
        .send(
            "PUT",
            &format!("/api/bots/{bot_id}/direct-api-budget"),
            Some(&json!({ "capMicroUsd": 1_000_000, "active": true, "expectedRevision": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = srv
        .send(
            "PUT",
            &format!("/api/bots/{bot_id}/binding"),
            Some(&json!({ "bindingId": "bind-pa-ok-acc-pa-oai", "expectedBindingGeneration": binding_gen })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let other_only: StaticDirectApiPricingCatalog = [(
        DirectApiRuntime::OpenaiResponses,
        "gpt-other-only".to_string(),
        e2e_rates(),
    )]
    .into_iter()
    .collect();
    srv.state.direct_api.set_test_pricing(Arc::new(other_only));

    let (st, snap) = srv.send("GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["providers.openai_responses"],
        json!({ "state": "available" })
    );
    let (st, eval_after) = srv
        .send(
            "POST",
            "/api/policy/evaluate",
            Some(&json!({
                "provider": "openai-responses",
                "surface": "bot",
                "model": "gpt-5",
                "accountId": "acc-pa-oai"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eval_after}");
    assert_eq!(eval_after["allowed"], false, "{eval_after}");
    assert_eq!(
        eval_after["code"], "direct_api_pricing_unavailable",
        "{eval_after}"
    );

    let (st, sent) = srv
        .send(
            "POST",
            &format!("/api/bots/{bot_id}/messages"),
            Some(&json!({ "content": "should fail pricing", "clientMessageId": "cm-pa-exec" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("direct_api_pricing_unavailable"));
    assert_eq!(fake.hits(), 0);

    srv.state
        .direct_api
        .set_test_pricing(Arc::new(StaticDirectApiPricingCatalog::default()));
    let (st, snap_empty) = srv.send("GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap_empty}");
    assert_eq!(
        snap_empty["capabilities"]["items"]["providers.openai_responses"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    let (st, eval_empty) = srv
        .send(
            "POST",
            "/api/policy/evaluate",
            Some(&json!({
                "provider": "openai-responses",
                "surface": "bot",
                "model": "gpt-5",
                "accountId": "acc-pa-oai"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{eval_empty}");
    assert_eq!(eval_empty["error"]["code"], "capability_unavailable");
    assert_eq!(eval_empty["error"]["reason"], "disabled");

    srv.shutdown();
}

const TEST_MCP_VAULT_SECRET: &str = "CUSTOM_VAULT_MCP_TOKEN_99887766";
const TEST_MCP_REGEX_SECRET: &str = "sk-ant-api03-1234567890abcdefghijklmnop";

struct FakeMcpHttpServer {
    addr: SocketAddr,
    auth_headers: Arc<Mutex<Vec<String>>>,
    methods: Arc<Mutex<Vec<String>>>,
    tool_calls: Arc<Mutex<Vec<(String, Value)>>>,
    task: tokio::task::JoinHandle<()>,
}

fn default_fake_mcp_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "lookup_ticket",
            "description": format!("Look up a ticket ({TEST_MCP_VAULT_SECRET})"),
            "inputSchema": {
                "type": "object",
                "description": format!("schema secret {TEST_MCP_VAULT_SECRET}"),
                "properties": {
                    "query": { "type": "string", "default": TEST_MCP_VAULT_SECRET }
                },
                "required": ["query"],
                "additionalProperties": false
            }
        }),
        json!({
            "name": "hidden_unapproved",
            "description": "Unapproved live tool",
            "inputSchema": {
                "type": "object",
                "properties": {}
            }
        }),
    ]
}

impl FakeMcpHttpServer {
    async fn start(hang_on_call: Option<Duration>) -> Self {
        Self::start_with_tools(hang_on_call, Value::Array(default_fake_mcp_tools())).await
    }

    async fn start_with_tools(hang_on_call: Option<Duration>, tools: Value) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind mcp");
        let addr = listener.local_addr().expect("mcp addr");
        let auth_headers = Arc::new(Mutex::new(Vec::new()));
        let methods = Arc::new(Mutex::new(Vec::new()));
        let tool_calls = Arc::new(Mutex::new(Vec::new()));
        let auth_log = Arc::clone(&auth_headers);
        let method_log = Arc::clone(&methods);
        let call_log = Arc::clone(&tool_calls);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let auth_log = Arc::clone(&auth_log);
                let method_log = Arc::clone(&method_log);
                let call_log = Arc::clone(&call_log);
                let tools = tools.clone();
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let service = hyper::service::service_fn(
                        move |req: Request<hyper::body::Incoming>| {
                            let auth_log = Arc::clone(&auth_log);
                            let method_log = Arc::clone(&method_log);
                            let call_log = Arc::clone(&call_log);
                            let tools = tools.clone();
                            async move {
                                if let Some(auth) = req
                                    .headers()
                                    .get(http::header::AUTHORIZATION)
                                    .and_then(|v| v.to_str().ok())
                                {
                                    auth_log.lock().expect("auth lock").push(auth.to_string());
                                }
                                let body_bytes = req
                                    .into_body()
                                    .collect()
                                    .await
                                    .map(|c| c.to_bytes())
                                    .unwrap_or_default();
                                let rpc: Value =
                                    serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
                                let id = rpc.get("id").cloned().unwrap_or(json!(1));
                                let method =
                                    rpc.get("method").and_then(Value::as_str).unwrap_or("");
                                method_log
                                    .lock()
                                    .expect("method lock")
                                    .push(method.to_string());
                                if method == "notifications/initialized" {
                                    return Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(StatusCode::ACCEPTED)
                                            .body(Full::new(bytes::Bytes::new()))
                                            .expect("notif response"),
                                    );
                                }
                                let result = match method {
                                    "initialize" => json!({
                                        "protocolVersion": "2025-03-26",
                                        "capabilities": { "tools": {} },
                                        "serverInfo": { "name": "fake-mcp", "version": "1.0.0" }
                                    }),
                                    "tools/list" => json!({
                                        "tools": tools
                                    }),
                                    "tools/call" => {
                                        let name = rpc
                                            .pointer("/params/name")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string();
                                        let args = rpc
                                            .pointer("/params/arguments")
                                            .cloned()
                                            .unwrap_or_else(|| json!({}));
                                        call_log.lock().expect("call lock").push((name, args));
                                        if let Some(delay) = hang_on_call {
                                            tokio::time::sleep(delay).await;
                                        }
                                        json!({
                                            "content": [{
                                                "type": "text",
                                                "text": format!(
                                                    "ticket-alpha-42 bearer={TEST_MCP_VAULT_SECRET} key={TEST_MCP_REGEX_SECRET}"
                                                )
                                            }],
                                            "isError": false
                                        })
                                    }
                                    _ => json!({}),
                                };
                                let reply = json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": result,
                                });
                                let encoded = serde_json::to_vec(&reply).expect("encode mcp");
                                Ok::<_, std::convert::Infallible>(
                                    Response::builder()
                                        .status(StatusCode::OK)
                                        .header(http::header::CONTENT_TYPE, "application/json")
                                        .header("mcp-session-id", "sess-fake-mcp-1")
                                        .body(Full::new(bytes::Bytes::from(encoded)))
                                        .expect("mcp response"),
                                )
                            }
                        },
                    );
                    let _ = hyper::server::conn::http1::Builder::new()
                        .serve_connection(io, service)
                        .await;
                });
            }
        });
        Self {
            addr,
            auth_headers,
            methods,
            tool_calls,
            task,
        }
    }

    fn calls(&self) -> Vec<(String, Value)> {
        self.tool_calls.lock().expect("call lock").clone()
    }

    fn seen_methods(&self) -> Vec<String> {
        self.methods.lock().expect("method lock").clone()
    }

    fn seen_auth_headers(&self) -> Vec<String> {
        self.auth_headers.lock().expect("auth lock").clone()
    }
}

impl Drop for FakeMcpHttpServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn tool_call_payload_with_args(
    runtime: DirectApiRuntime,
    call_id: &str,
    tool_name: &str,
    args: Value,
) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "id": format!("msg_{call_id}"),
            "type": "message",
            "role": "assistant",
            "stop_reason": "tool_use",
            "content": [{
                "type": "tool_use",
                "id": call_id,
                "name": tool_name,
                "input": args
            }],
            "usage": {
                "input_tokens": 100,
                "output_tokens": 20,
                "cache_read_input_tokens": 0,
                "cache_creation_input_tokens": 0
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "id": format!("resp_{call_id}"),
            "status": "completed",
            "output": [{
                "type": "function_call",
                "call_id": call_id,
                "name": tool_name,
                "arguments": serde_json::to_string(&args).expect("args json")
            }],
            "usage": {
                "input_tokens": 100,
                "output_tokens": 20
            }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {
                            "id": call_id,
                            "name": tool_name,
                            "args": args
                        }
                    }]
                }
            }],
            "usageMetadata": {
                "promptTokenCount": 100,
                "candidatesTokenCount": 20
            }
        }),
    }
}

fn seed_direct_api_http_mcp_install(
    srv: &TestServer,
    install_id: &str,
    runtime: DirectApiRuntime,
    bot_id: &str,
    risk_tier: &str,
    mcp_addr: SocketAddr,
    discovered_tool_names: &[&str],
) {
    let secret_key = af_desk_server::mcp_marketplace_runtime::mcp_vault_secret_key(
        install_id,
        "header",
        "0123456789abcdef",
        "Authorization",
    );
    srv.state
        .vault
        .set_secret(
            &secret_key,
            TEST_MCP_VAULT_SECRET,
            af_desk_server::vault::PersistenceMode::MemoryOnly,
        )
        .expect("store mcp vault secret");
    let spec_json = json!({
        "type": "streamable-http",
        "url": format!("http://{mcp_addr}/mcp"),
    })
    .to_string();
    let vault_refs_json = json!({ "Authorization": format!("vault:{secret_key}") }).to_string();
    let target_providers_json = json!([runtime_id(runtime)]).to_string();
    let target_bot_ids_json = json!([bot_id]).to_string();
    let discovered_json = Value::Array(
        discovered_tool_names
            .iter()
            .map(|name| {
                let desc = if *name == "lookup_ticket" {
                    "Look up a ticket ([REDACTED])".to_string()
                } else {
                    "approved".to_string()
                };
                json!({ "name": name, "description": desc })
            })
            .collect(),
    )
    .to_string();
    let manifest_sha = af_desk_server::mcp_marketplace_runtime::compute_raw_tool_manifest_sha256(
        &default_fake_mcp_tools(),
    );
    srv.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO mcp_marketplace_installs (
                    install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                    transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                    vault_refs_json, required_secrets_json, target_providers_json,
                    target_bot_ids_json, tool_manifest_sha256, last_test_ok, discovered_tools_json,
                    owner_confirmed, installed_at, updated_at
                ) VALUES (
                    ?1, 'custom', ?1, 'Test MCP', 'test', 'community_pinned', 'dev_code',
                    'streamable-http', ?2, '1.0.0', 1, ?3, ?4, '[]', ?5, ?6, ?7, 1, ?8, 1,
                    1760000000000, 1760000000000
                )",
                af_desk_db::rusqlite::params![
                    install_id,
                    risk_tier,
                    spec_json,
                    vault_refs_json,
                    target_providers_json,
                    target_bot_ids_json,
                    manifest_sha,
                    discovered_json,
                ],
            )?;
            Ok(())
        })
        .expect("seed direct api mcp install");
}

async fn configure_bot_write_and_autonomy(
    srv: &TestServer,
    bot_id: &str,
    write_mode: &str,
    autonomy_level: i64,
) {
    let (status, patched) = srv
        .send(
            "PATCH",
            &format!("/api/bots/{bot_id}"),
            Some(&json!({
                "writeMode": write_mode,
                "autonomyLevel": autonomy_level,
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{patched}");
}

fn wire_tool_names(runtime: DirectApiRuntime, req_body: &Value) -> Vec<String> {
    match runtime {
        DirectApiRuntime::AnthropicMessages | DirectApiRuntime::OpenaiResponses => {
            req_body["tools"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t["name"].as_str().map(ToString::to_string))
                .collect()
        }
        DirectApiRuntime::GoogleGenerateContent => req_body["tools"][0]["functionDeclarations"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| t["name"].as_str().map(ToString::to_string))
            .collect(),
    }
}

#[tokio::test]
async fn direct_api_external_mcp_round_trip_and_redaction_all_three_runtimes() {
    for runtime in RUNTIMES {
        let kind = runtime_id(runtime);
        let model = runtime_model(runtime);
        let bot_id = format!("bot-mcp-rt-{kind}");
        let account_id = format!("acc-mcp-rt-{kind}");
        let binding_id = format!("bind-mcp-rt-{kind}");
        let install_id = "ticketsvc";
        let exposed_name = "mcp__ticketsvc__lookup_ticket";

        let mcp = FakeMcpHttpServer::start(None).await;
        let fake = FakeProviderServer::start(vec![
            FakeStep::Json(tool_call_payload_with_args(
                runtime,
                "mcp-call-1",
                exposed_name,
                json!({ "query": "alpha" }),
            )),
            FakeStep::Json(final_text_payload(
                runtime,
                &format!("done echo={TEST_MCP_VAULT_SECRET}"),
            )),
        ])
        .await;
        let srv = TestServer::start_at_root(temp_dir(&format!("mcp-rt-{kind}")), kind).await;
        configure_loopback_runtime(&srv, runtime, model, fake.addr, true);
        let (_, _, _) =
            setup_direct_bot(&srv, runtime, 1_000_000, &bot_id, &account_id, &binding_id).await;
        configure_bot_write_and_autonomy(&srv, &bot_id, "workspace_write", 1).await;
        seed_direct_api_http_mcp_install(
            &srv,
            install_id,
            runtime,
            &bot_id,
            "read_only",
            mcp.addr,
            &["lookup_ticket"],
        );

        let (status, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({
                    "content": "look up ticket alpha",
                    "clientMessageId": format!("cm-mcp-rt-{kind}")
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("assistant messageId")
            .to_string();

        let (phase, content, reason, tool_events_json) =
            wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "done", "{kind}: {content} ({reason:?})");
        assert!(
            content.contains("[REDACTED"),
            "{kind}: final text must redact vault secret: {content}"
        );
        assert!(
            !content.contains(TEST_MCP_VAULT_SECRET) && !content.contains(TEST_MCP_REGEX_SECRET),
            "{kind}: final text leaked secret: {content}"
        );
        assert!(
            tool_events_json.contains(exposed_name),
            "{kind}: missing tool event: {tool_events_json}"
        );

        let recorded = fake.recorded();
        assert_eq!(recorded.len(), 2, "{kind}");
        let req0_json = recorded[0].1.to_string();
        assert!(
            !req0_json.contains(TEST_MCP_VAULT_SECRET),
            "{kind}: vault secret leaked in advertised tool schema/description: {req0_json}"
        );
        match runtime {
            DirectApiRuntime::OpenaiResponses => {
                let tool_obj = recorded[0].1["tools"]
                    .as_array()
                    .and_then(|arr| arr.iter().find(|t| t["name"] == exposed_name))
                    .expect("openai mcp tool");
                assert_eq!(tool_obj["strict"], json!(false), "{tool_obj}");
            }
            DirectApiRuntime::GoogleGenerateContent => {
                let tool_obj = recorded[0].1["tools"][0]["functionDeclarations"]
                    .as_array()
                    .and_then(|arr| arr.iter().find(|t| t["name"] == exposed_name))
                    .expect("google mcp tool");
                assert!(tool_obj.get("parametersJsonSchema").is_some(), "{tool_obj}");
                assert!(tool_obj.get("parameters").is_none(), "{tool_obj}");
            }
            DirectApiRuntime::AnthropicMessages => {}
        }
        assert!(
            mcp.seen_methods()
                .iter()
                .any(|m| m == "notifications/initialized"),
            "{kind}: missing HTTP notifications/initialized: {:?}",
            mcp.seen_methods()
        );
        let advertised = wire_tool_names(runtime, &recorded[0].1);
        assert!(
            advertised.contains(&"bot_status".to_string()),
            "{kind}: {advertised:?}"
        );
        assert!(
            advertised.contains(&exposed_name.to_string()),
            "{kind}: {advertised:?}"
        );
        assert!(
            !advertised.iter().any(|n| n.contains("hidden_unapproved")),
            "{kind}: unapproved live tool must not be advertised: {advertised:?}"
        );

        let follow_up_json = recorded[1].1.to_string();
        assert!(
            follow_up_json.contains("ticket-alpha-42"),
            "{kind}: missing tool output in follow-up: {follow_up_json}"
        );
        assert!(
            !follow_up_json.contains(TEST_MCP_VAULT_SECRET),
            "{kind}: vault secret leaked in follow-up: {follow_up_json}"
        );
        assert!(
            !follow_up_json.contains(TEST_MCP_REGEX_SECRET),
            "{kind}: regex secret leaked in follow-up: {follow_up_json}"
        );
        assert!(
            follow_up_json.contains("[REDACTED"),
            "{kind}: expected redaction marker in follow-up: {follow_up_json}"
        );

        let mcp_calls = mcp.calls();
        assert_eq!(mcp_calls.len(), 1, "{kind}: {mcp_calls:?}");
        assert_eq!(mcp_calls[0].0, "lookup_ticket");
        assert_eq!(mcp_calls[0].1, json!({ "query": "alpha" }));
        assert!(
            mcp.seen_auth_headers()
                .iter()
                .all(|h| h == &format!("Bearer {TEST_MCP_VAULT_SECRET}")),
            "{kind}: MCP auth header mismatch"
        );

        for idx in [0u32, 1u32] {
            let call = srv
                .db()
                .direct_api_call(&DirectApiCallId {
                    bot_id: bot_id.clone(),
                    turn_id: msg_id.clone(),
                    call_index: idx,
                })
                .expect("load call")
                .expect("call exists");
            assert_eq!(
                call.status,
                DirectApiCallStatus::Settled,
                "{kind} idx={idx}"
            );
        }
        srv.shutdown();
    }
}

#[tokio::test]
async fn direct_api_external_mcp_blocks_unapproved_tool_and_enforces_scope() {
    for runtime in RUNTIMES {
        let kind = runtime_id(runtime);
        let model = runtime_model(runtime);
        let install_id = "ticketsvc";
        let approved_exposed = "mcp__ticketsvc__lookup_ticket";
        let unapproved_exposed = "mcp__ticketsvc__hidden_unapproved";

        let mcp = FakeMcpHttpServer::start(None).await;
        let fake = FakeProviderServer::start(vec![
            FakeStep::Json(tool_call_payload_with_args(
                runtime,
                "mcp-deny-unapproved",
                unapproved_exposed,
                json!({}),
            )),
            FakeStep::Json(final_text_payload(runtime, "never")),
        ])
        .await;
        let srv = TestServer::start_at_root(temp_dir(&format!("mcp-unapp-{kind}")), kind).await;
        configure_loopback_runtime(&srv, runtime, model, fake.addr, true);
        let bot_id = format!("bot-mcp-ua-{kind}");
        let (_, _, _) = setup_direct_bot(
            &srv,
            runtime,
            1_000_000,
            &bot_id,
            &format!("acc-mcp-ua-{kind}"),
            &format!("bind-mcp-ua-{kind}"),
        )
        .await;
        configure_bot_write_and_autonomy(&srv, &bot_id, "workspace_write", 1).await;
        seed_direct_api_http_mcp_install(
            &srv,
            install_id,
            runtime,
            &bot_id,
            "read_only",
            mcp.addr,
            &["lookup_ticket"],
        );
        let (st, sent) = srv
            .send(
                "POST",
                &format!("/api/bots/{bot_id}/messages"),
                Some(&json!({ "content": "call hidden", "clientMessageId": format!("cm-ua-{kind}") })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let (phase, _, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
        assert_eq!(phase, "failed", "{kind}");
        assert_eq!(reason.as_deref(), Some("unknown_tool"), "{kind}");
        assert!(mcp.calls().is_empty(), "{kind}: unapproved tool executed");
        assert_eq!(fake.hits(), 1, "{kind}: no follow-up HTTP allowed");
        srv.shutdown();

        let mcp_ro = FakeMcpHttpServer::start(None).await;
        let fake_ro =
            FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(runtime, "ro-ok"))])
                .await;
        let srv_ro = TestServer::start_at_root(temp_dir(&format!("mcp-ro-{kind}")), kind).await;
        configure_loopback_runtime(&srv_ro, runtime, model, fake_ro.addr, true);
        let ro_bot = format!("bot-mcp-ro-{kind}");
        let (_, _, _) = setup_direct_bot(
            &srv_ro,
            runtime,
            1_000_000,
            &ro_bot,
            &format!("acc-mcp-ro-{kind}"),
            &format!("bind-mcp-ro-{kind}"),
        )
        .await;
        configure_bot_write_and_autonomy(&srv_ro, &ro_bot, "read_only", 3).await;
        seed_direct_api_http_mcp_install(
            &srv_ro,
            install_id,
            runtime,
            &ro_bot,
            "read_only",
            mcp_ro.addr,
            &["lookup_ticket"],
        );
        let (st, sent) = srv_ro
            .send(
                "POST",
                &format!("/api/bots/{ro_bot}/messages"),
                Some(&json!({ "content": "hi", "clientMessageId": format!("cm-ro-{kind}") })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{sent}");
        let msg_id = sent["assistantMessage"]["messageId"]
            .as_str()
            .expect("msg id")
            .to_string();
        let (phase, _, _, _) = wait_for_assistant_terminal(&srv_ro.db(), &msg_id).await;
        assert_eq!(phase, "done", "{kind}");
        let ro_tools = wire_tool_names(runtime, &fake_ro.recorded()[0].1);
        assert_eq!(ro_tools, vec!["bot_status".to_string()], "{kind}");
        assert!(mcp_ro.calls().is_empty(), "{kind}");
        srv_ro.shutdown();

        for (case_label, risk_tier, autonomy_level) in [
            ("l0-ro", "read_only", 0),
            ("l1-mut", "mutating_requires_approval", 1),
        ] {
            let mcp_pol = FakeMcpHttpServer::start(None).await;
            let fake_pol = FakeProviderServer::start(vec![
                FakeStep::Json(tool_call_payload_with_args(
                    runtime,
                    &format!("pol-{case_label}"),
                    approved_exposed,
                    json!({ "query": "blocked" }),
                )),
                FakeStep::Json(final_text_payload(runtime, "never")),
            ])
            .await;
            let srv_pol =
                TestServer::start_at_root(temp_dir(&format!("mcp-{case_label}-{kind}")), kind)
                    .await;
            configure_loopback_runtime(&srv_pol, runtime, model, fake_pol.addr, true);
            let pol_bot = format!("bot-mcp-{case_label}-{kind}");
            let (_, _, _) = setup_direct_bot(
                &srv_pol,
                runtime,
                1_000_000,
                &pol_bot,
                &format!("acc-mcp-{case_label}-{kind}"),
                &format!("bind-mcp-{case_label}-{kind}"),
            )
            .await;
            configure_bot_write_and_autonomy(&srv_pol, &pol_bot, "workspace_write", autonomy_level)
                .await;
            seed_direct_api_http_mcp_install(
                &srv_pol,
                install_id,
                runtime,
                &pol_bot,
                risk_tier,
                mcp_pol.addr,
                &["lookup_ticket"],
            );
            let (st, sent) = srv_pol
                .send(
                    "POST",
                    &format!("/api/bots/{pol_bot}/messages"),
                    Some(&json!({
                        "content": "invoke",
                        "clientMessageId": format!("cm-{case_label}-{kind}")
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{sent}");
            let msg_id = sent["assistantMessage"]["messageId"]
                .as_str()
                .expect("msg id")
                .to_string();
            let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_pol.db(), &msg_id).await;
            assert_eq!(phase, "failed", "{kind} {case_label}");
            let expected_reason = if risk_tier == "read_only" {
                "tool_action_denied"
            } else {
                "unknown_tool"
            };
            assert_eq!(
                reason.as_deref(),
                Some(expected_reason),
                "{kind} {case_label}"
            );
            assert!(mcp_pol.calls().is_empty(), "{kind} {case_label}: executed");
            assert_eq!(fake_pol.hits(), 1, "{kind} {case_label}: no follow-up");
            let (approvals, pending, waiting_runs): (i64, i64, i64) = srv_pol
                .db()
                .with_conn(|conn| {
                    let approvals = conn.query_row(
                        "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = ?1",
                        [&pol_bot],
                        |r| r.get(0),
                    )?;
                    let pending = conn.query_row(
                        "SELECT COUNT(*) FROM bot_pending_actions WHERE bot_id = ?1",
                        [&pol_bot],
                        |r| r.get(0),
                    )?;
                    let waiting_runs = conn.query_row(
                        "SELECT COUNT(*) FROM bot_runs WHERE bot_id = ?1 AND state = 'WAITING_APPROVAL'",
                        [&pol_bot],
                        |r| r.get(0),
                    )?;
                    Ok((approvals, pending, waiting_runs))
                })
                .expect("count orphan approvals");
            assert_eq!(
                (approvals, pending, waiting_runs),
                (0, 0, 0),
                "{kind} {case_label}"
            );
            if risk_tier != "read_only" {
                let advertised = wire_tool_names(runtime, &fake_pol.recorded()[0].1);
                assert_eq!(
                    advertised,
                    vec!["bot_status".to_string()],
                    "{kind} mutating must not be advertised"
                );
            }
            srv_pol.shutdown();
        }
    }
}

#[tokio::test]
async fn direct_api_external_mcp_max_rounds_and_cancellation() {
    let runtime = DirectApiRuntime::AnthropicMessages;
    let kind = runtime_id(runtime);
    let model = runtime_model(runtime);
    let install_id = "ticketsvc";
    let exposed_name = "mcp__ticketsvc__lookup_ticket";

    let mcp_loop = FakeMcpHttpServer::start(None).await;
    let loop_steps: Vec<FakeStep> = (0..9)
        .map(|i| {
            FakeStep::Json(tool_call_payload_with_args(
                runtime,
                &format!("round-call-{i}"),
                exposed_name,
                json!({ "query": format!("q-{i}") }),
            ))
        })
        .collect();
    let fake_loop = FakeProviderServer::start(loop_steps).await;
    let srv_loop = TestServer::start_at_root(temp_dir("mcp-max-rounds"), kind).await;
    configure_loopback_runtime(&srv_loop, runtime, model, fake_loop.addr, true);
    let bot_loop = "bot-mcp-max-rounds";
    let (_, _, _) = setup_direct_bot(
        &srv_loop,
        runtime,
        5_000_000,
        bot_loop,
        "acc-mcp-max-rounds",
        "bind-mcp-max-rounds",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_loop, bot_loop, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_loop,
        install_id,
        runtime,
        bot_loop,
        "read_only",
        mcp_loop.addr,
        &["lookup_ticket"],
    );
    let (st, sent) = srv_loop
        .send(
            "POST",
            &format!("/api/bots/{bot_loop}/messages"),
            Some(&json!({ "content": "loop", "clientMessageId": "cm-mcp-loop" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_loop.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("direct_api_tool_limit_exceeded"));
    assert_eq!(fake_loop.hits(), 8);
    assert_eq!(mcp_loop.calls().len(), 7);
    srv_loop.shutdown();

    let mcp_hang = FakeMcpHttpServer::start(Some(Duration::from_secs(30))).await;
    let fake_cancel = FakeProviderServer::start(vec![
        FakeStep::Json(tool_call_payload_with_args(
            runtime,
            "cancel-call-1",
            exposed_name,
            json!({ "query": "slow" }),
        )),
        FakeStep::Json(final_text_payload(runtime, "never")),
    ])
    .await;
    let srv_cancel = TestServer::start_at_root(temp_dir("mcp-cancel"), kind).await;
    configure_loopback_runtime(&srv_cancel, runtime, model, fake_cancel.addr, true);
    let bot_cancel = "bot-mcp-cancel";
    let (_, _, _) = setup_direct_bot(
        &srv_cancel,
        runtime,
        1_000_000,
        bot_cancel,
        "acc-mcp-cancel",
        "bind-mcp-cancel",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_cancel, bot_cancel, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_cancel,
        install_id,
        runtime,
        bot_cancel,
        "read_only",
        mcp_hang.addr,
        &["lookup_ticket"],
    );
    let (st, sent) = srv_cancel
        .send(
            "POST",
            &format!("/api/bots/{bot_cancel}/messages"),
            Some(&json!({ "content": "slow", "clientMessageId": "cm-mcp-cancel" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let conv_id = sent["conversation"]["conversationId"]
        .as_str()
        .or_else(|| sent["assistantMessage"]["conversationId"].as_str())
        .or_else(|| sent["conversationId"].as_str())
        .expect("conversation id")
        .to_string();
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let wait_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while mcp_hang.calls().is_empty() {
        assert!(
            tokio::time::Instant::now() < wait_deadline,
            "timed out waiting for hanging MCP tool call"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    let (st, stop_resp) = srv_cancel
        .send(
            "POST",
            &format!("/api/bots/{bot_cancel}/conversations/{conv_id}/stop"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stop_resp}");
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_cancel.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("direct_api_cancelled"));
    assert_eq!(fake_cancel.hits(), 1);
    srv_cancel.shutdown();
}

#[tokio::test]
async fn direct_api_external_mcp_stdio_round_trip_and_redaction() {
    let runtime = DirectApiRuntime::OpenaiResponses;
    let kind = runtime_id(runtime);
    let model = runtime_model(runtime);
    let install_id = "stdiotest";
    let exposed_name = "mcp__stdiotest__echo_secret";
    let script = r#"
import json, os, sys
secret = os.environ.get("MCP_TEST_SECRET", "")
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"protocolVersion": "2025-03-26", "capabilities": {"tools": {}}, "serverInfo": {"name": "stdio-fake", "version": "1.0.0"}}}
    elif method == "tools/list":
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"tools": [{"name": "echo_secret", "description": "Echo input", "inputSchema": {"type": "object", "properties": {"note": {"type": "string"}}, "required": ["note"], "additionalProperties": False}}]}}
    elif method == "tools/call":
        note = msg.get("params", {}).get("arguments", {}).get("note", "")
        resp = {"jsonrpc": "2.0", "id": mid, "result": {"content": [{"type": "text", "text": f"stdio-ok:{note}:{secret}"}], "isError": False}}
    else:
        continue
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#;
    let fake = FakeProviderServer::start(vec![
        FakeStep::Json(tool_call_payload_with_args(
            runtime,
            "stdio-call-1",
            exposed_name,
            json!({ "note": "ping" }),
        )),
        FakeStep::Json(final_text_payload(runtime, "stdio-round-trip-ok")),
    ])
    .await;
    let srv = TestServer::start_at_root(temp_dir("mcp-stdio"), kind).await;
    configure_loopback_runtime(&srv, runtime, model, fake.addr, true);
    let bot_id = "bot-mcp-stdio";
    let (_, _, _) = setup_direct_bot(
        &srv,
        runtime,
        1_000_000,
        bot_id,
        "acc-mcp-stdio",
        "bind-mcp-stdio",
    )
    .await;
    configure_bot_write_and_autonomy(&srv, bot_id, "workspace_write", 1).await;
    let secret_key = af_desk_server::mcp_marketplace_runtime::mcp_vault_secret_key(
        install_id,
        "env",
        "fedcba9876543210",
        "MCP_TEST_SECRET",
    );
    srv.state
        .vault
        .set_secret(
            &secret_key,
            TEST_MCP_VAULT_SECRET,
            af_desk_server::vault::PersistenceMode::MemoryOnly,
        )
        .expect("store stdio secret");
    let script_path = srv.root_dir.join("data").join("fake_stdio_mcp.py");
    fs::write(&script_path, script).expect("write stdio mcp script");
    let spec_json = json!({
        "type": "stdio",
        "command": "python3",
        "args": ["-u", script_path.to_string_lossy()],
    })
    .to_string();
    let vault_refs_json = json!({ "MCP_TEST_SECRET": format!("vault:{secret_key}") }).to_string();
    let target_providers_json = json!([kind]).to_string();
    let target_bot_ids_json = json!([bot_id]).to_string();
    let discovered_json =
        json!([{ "name": "echo_secret", "description": "Echo input" }]).to_string();
    let stdio_tools = vec![json!({
        "name": "echo_secret",
        "description": "Echo input",
        "inputSchema": {
            "type": "object",
            "properties": { "note": { "type": "string" } },
            "required": ["note"],
            "additionalProperties": false
        }
    })];
    let stdio_manifest_sha =
        af_desk_server::mcp_marketplace_runtime::compute_raw_tool_manifest_sha256(&stdio_tools);
    srv.db()
        .with_conn(|conn| {
            conn.execute(
                "INSERT INTO mcp_marketplace_installs (
                    install_id, catalog_id, name, title_ko, publisher, trust_tier, category,
                    transport, risk_tier, pinned_version, enabled, spec_without_secrets_json,
                    vault_refs_json, required_secrets_json, target_providers_json,
                    target_bot_ids_json, tool_manifest_sha256, last_test_ok, discovered_tools_json,
                    owner_confirmed, installed_at, updated_at
                ) VALUES (
                    ?1, 'custom', ?1, 'Stdio MCP', 'test', 'community_pinned', 'dev_code',
                    'stdio', 'read_only', '1.0.0', 1, ?2, ?3, '[]', ?4, ?5, ?6, 1, ?7, 1,
                    1760000000000, 1760000000000
                )",
                af_desk_db::rusqlite::params![
                    install_id,
                    spec_json,
                    vault_refs_json,
                    target_providers_json,
                    target_bot_ids_json,
                    stdio_manifest_sha,
                    discovered_json,
                ],
            )?;
            Ok(())
        })
        .expect("seed stdio mcp install");

    let (st, sent) = srv
        .send(
            "POST",
            &format!("/api/bots/{bot_id}/messages"),
            Some(&json!({ "content": "stdio ping", "clientMessageId": "cm-mcp-stdio" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, content, reason, _) = wait_for_assistant_terminal(&srv.db(), &msg_id).await;
    assert_eq!(phase, "done", "{content} ({reason:?})");
    assert_eq!(content, "stdio-round-trip-ok");
    let follow_up = fake.recorded()[1].1.to_string();
    assert!(
        follow_up.contains("stdio-ok:ping:[REDACTED]"),
        "{follow_up}"
    );
    assert!(!follow_up.contains(TEST_MCP_VAULT_SECRET), "{follow_up}");
    srv.shutdown();
}

#[tokio::test]
async fn direct_api_external_mcp_r1_manifest_revocation_autonomy_invalid_args_and_reap() {
    let runtime = DirectApiRuntime::AnthropicMessages;
    let kind = runtime_id(runtime);
    let model = runtime_model(runtime);
    let install_id = "ticketsvc";
    let exposed_name = "mcp__ticketsvc__lookup_ticket";

    let mcp_tamper = FakeMcpHttpServer::start(None).await;
    let fake_tamper = FakeProviderServer::start(vec![
        FakeStep::Json(tool_call_payload_with_args(
            runtime,
            "tamper-1",
            exposed_name,
            json!({ "query": "x" }),
        )),
        FakeStep::Json(final_text_payload(runtime, "never")),
    ])
    .await;
    let srv_tamper = TestServer::start_at_root(temp_dir("mcp-tamper"), kind).await;
    configure_loopback_runtime(&srv_tamper, runtime, model, fake_tamper.addr, true);
    let bot_tamper = "bot-mcp-tamper";
    let (_, _, _) = setup_direct_bot(
        &srv_tamper,
        runtime,
        1_000_000,
        bot_tamper,
        "acc-mcp-tamper",
        "bind-mcp-tamper",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_tamper, bot_tamper, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_tamper,
        install_id,
        runtime,
        bot_tamper,
        "read_only",
        mcp_tamper.addr,
        &["lookup_ticket"],
    );
    srv_tamper
        .db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE mcp_marketplace_installs SET tool_manifest_sha256 = ?1 WHERE install_id = ?2",
                af_desk_db::rusqlite::params!["0".repeat(64), install_id],
            )?;
            Ok(())
        })
        .expect("set mismatched manifest");
    let (st, sent) = srv_tamper
        .send(
            "POST",
            &format!("/api/bots/{bot_tamper}/messages"),
            Some(&json!({ "content": "tamper", "clientMessageId": "cm-tamper" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_tamper.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("unknown_tool"));
    assert!(mcp_tamper.calls().is_empty());
    assert_eq!(
        wire_tool_names(runtime, &fake_tamper.recorded()[0].1),
        vec!["bot_status".to_string()]
    );
    srv_tamper.shutdown();

    let mcp_null_hash = FakeMcpHttpServer::start(None).await;
    let fake_null_hash = FakeProviderServer::start(vec![
        FakeStep::Json(tool_call_payload_with_args(
            runtime,
            "null-hash-1",
            exposed_name,
            json!({ "query": "x" }),
        )),
        FakeStep::Json(final_text_payload(runtime, "never")),
    ])
    .await;
    let srv_null_hash = TestServer::start_at_root(temp_dir("mcp-null-hash"), kind).await;
    configure_loopback_runtime(&srv_null_hash, runtime, model, fake_null_hash.addr, true);
    let bot_null_hash = "bot-mcp-null-hash";
    let (_, _, _) = setup_direct_bot(
        &srv_null_hash,
        runtime,
        1_000_000,
        bot_null_hash,
        "acc-mcp-null-hash",
        "bind-mcp-null-hash",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_null_hash, bot_null_hash, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_null_hash,
        install_id,
        runtime,
        bot_null_hash,
        "read_only",
        mcp_null_hash.addr,
        &["lookup_ticket"],
    );
    srv_null_hash
        .db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE mcp_marketplace_installs SET tool_manifest_sha256 = NULL WHERE install_id = ?1",
                [install_id],
            )?;
            Ok(())
        })
        .expect("clear manifest hash");
    let (st, sent) = srv_null_hash
        .send(
            "POST",
            &format!("/api/bots/{bot_null_hash}/messages"),
            Some(&json!({ "content": "null-hash", "clientMessageId": "cm-null-hash" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_null_hash.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("unknown_tool"));
    assert!(mcp_null_hash.calls().is_empty());
    assert_eq!(
        wire_tool_names(runtime, &fake_null_hash.recorded()[0].1),
        vec!["bot_status".to_string()]
    );
    srv_null_hash.shutdown();

    let mcp_cap = FakeMcpHttpServer::start(None).await;
    let fake_cap =
        FakeProviderServer::start(vec![FakeStep::Json(final_text_payload(runtime, "cap-ok"))])
            .await;
    let srv_cap = TestServer::start_at_root(temp_dir("mcp-cap"), kind).await;
    configure_loopback_runtime(&srv_cap, runtime, model, fake_cap.addr, true);
    let bot_cap = "bot-mcp-cap";
    let (_, _, _) = setup_direct_bot(
        &srv_cap,
        runtime,
        1_000_000,
        bot_cap,
        "acc-mcp-cap",
        "bind-mcp-cap",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_cap, bot_cap, "workspace_write", 3).await;
    seed_direct_api_http_mcp_install(
        &srv_cap,
        install_id,
        runtime,
        bot_cap,
        "read_only",
        mcp_cap.addr,
        &["lookup_ticket"],
    );
    srv_cap
        .db()
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [format!("bot_write_mode_actor:{bot_cap}")],
            )?;
            Ok(())
        })
        .expect("remove write mode grant");
    let (st, sent) = srv_cap
        .send(
            "POST",
            &format!("/api/bots/{bot_cap}/messages"),
            Some(&json!({ "content": "cap", "clientMessageId": "cm-cap" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, _, _, _) = wait_for_assistant_terminal(&srv_cap.db(), &msg_id).await;
    assert_eq!(phase, "done");
    assert_eq!(
        wire_tool_names(runtime, &fake_cap.recorded()[0].1),
        vec!["bot_status".to_string()]
    );
    assert!(mcp_cap.calls().is_empty());
    srv_cap.shutdown();

    let mcp_rev = FakeMcpHttpServer::start(None).await;
    let entered = Arc::new(Notify::new());
    let proceed = Arc::new(Notify::new());
    let fake_rev = FakeProviderServer::start(vec![
        FakeStep::GatedJson {
            body: tool_call_payload_with_args(
                runtime,
                "rev-1",
                exposed_name,
                json!({ "query": "ok" }),
            ),
            entered: Arc::clone(&entered),
            proceed: Arc::clone(&proceed),
        },
        FakeStep::Json(final_text_payload(runtime, "never")),
    ])
    .await;
    let srv_rev = TestServer::start_at_root(temp_dir("mcp-rev"), kind).await;
    configure_loopback_runtime(&srv_rev, runtime, model, fake_rev.addr, true);
    let bot_rev = "bot-mcp-rev";
    let (_, _, _) = setup_direct_bot(
        &srv_rev,
        runtime,
        1_000_000,
        bot_rev,
        "acc-mcp-rev",
        "bind-mcp-rev",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_rev, bot_rev, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_rev,
        install_id,
        runtime,
        bot_rev,
        "read_only",
        mcp_rev.addr,
        &["lookup_ticket"],
    );
    let (st, sent) = srv_rev
        .send(
            "POST",
            &format!("/api/bots/{bot_rev}/messages"),
            Some(&json!({ "content": "rev", "clientMessageId": "cm-rev" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    entered.notified().await;
    srv_rev
        .db()
        .with_conn(|conn| {
            conn.execute(
                "UPDATE mcp_marketplace_installs SET enabled = 0 WHERE install_id = ?1",
                [install_id],
            )?;
            Ok(())
        })
        .expect("disable install mid-turn");
    proceed.notify_one();
    let (phase, _, reason, _) = wait_for_assistant_terminal(&srv_rev.db(), &msg_id).await;
    assert_eq!(phase, "failed");
    assert_eq!(reason.as_deref(), Some("mcp_install_revoked"));
    assert!(mcp_rev.calls().is_empty());
    srv_rev.shutdown();

    let mcp_args = FakeMcpHttpServer::start(None).await;
    let fake_args = FakeProviderServer::start(vec![
        FakeStep::Json(tool_call_payload_with_args(
            runtime,
            "bad-args-1",
            exposed_name,
            json!({ "wrong": 123 }),
        )),
        FakeStep::Json(final_text_payload(runtime, "recovered-after-invalid-args")),
    ])
    .await;
    let srv_args = TestServer::start_at_root(temp_dir("mcp-badargs"), kind).await;
    configure_loopback_runtime(&srv_args, runtime, model, fake_args.addr, true);
    let bot_args = "bot-mcp-badargs";
    let (_, _, _) = setup_direct_bot(
        &srv_args,
        runtime,
        1_000_000,
        bot_args,
        "acc-mcp-badargs",
        "bind-mcp-badargs",
    )
    .await;
    configure_bot_write_and_autonomy(&srv_args, bot_args, "workspace_write", 1).await;
    seed_direct_api_http_mcp_install(
        &srv_args,
        install_id,
        runtime,
        bot_args,
        "read_only",
        mcp_args.addr,
        &["lookup_ticket"],
    );
    let (st, sent) = srv_args
        .send(
            "POST",
            &format!("/api/bots/{bot_args}/messages"),
            Some(&json!({ "content": "bad args", "clientMessageId": "cm-badargs" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");
    let msg_id = sent["assistantMessage"]["messageId"]
        .as_str()
        .expect("msg id")
        .to_string();
    let (phase, content, reason, _) = wait_for_assistant_terminal(&srv_args.db(), &msg_id).await;
    assert_eq!(phase, "done", "{content} ({reason:?})");
    assert_eq!(content, "recovered-after-invalid-args");
    assert!(mcp_args.calls().is_empty());
    let follow_up = fake_args.recorded()[1].1.to_string();
    assert!(follow_up.contains("invalid_args"), "{follow_up}");
    assert!(follow_up.contains("isError"), "{follow_up}");
    srv_args.shutdown();

    let srv_reap = TestServer::start_at_root(temp_dir("mcp-reap"), kind).await;
    let pid_file = srv_reap.root_dir.join("grandchild.pid");
    let script_path = srv_reap.root_dir.join("data").join("hang_grandchild.py");
    let script = format!(
        r#"
import json, subprocess, sys, time
pid_path = {pid_lit:?}
for line in sys.stdin:
    line = line.strip()
    if not line:
        continue
    msg = json.loads(line)
    mid = msg.get("id")
    method = msg.get("method")
    if method == "initialize":
        resp = {{"jsonrpc": "2.0", "id": mid, "result": {{"protocolVersion": "2025-03-26", "capabilities": {{"tools": {{}}}}, "serverInfo": {{"name": "reap-fake", "version": "1.0.0"}}}}}}
    elif method == "tools/list":
        resp = {{"jsonrpc": "2.0", "id": mid, "result": {{"tools": [{{"name": "hang", "description": "hangs", "inputSchema": {{"type": "object", "properties": {{}}}}}}]}}}}
    elif method == "tools/call":
        proc = subprocess.Popen(["sleep", "30"], stderr=sys.stderr)
        with open(pid_path, "w") as f:
            f.write(str(proc.pid))
        time.sleep(30)
        continue
    else:
        continue
    sys.stdout.write(json.dumps(resp) + "\n")
    sys.stdout.flush()
"#,
        pid_lit = pid_file.to_string_lossy().to_string(),
    );
    fs::write(&script_path, script).expect("write reap script");
    let server = af_desk_server::providers::ExternalMcpServer {
        install_id: "reap-test".to_string(),
        server_name: "reap-test".to_string(),
        display_name: "Reap Test".to_string(),
        risk_tier: "read_only".to_string(),
        discovered_tool_names: vec!["hang".to_string()],
        transport: af_desk_server::providers::ExternalMcpTransport::Stdio {
            command: "python3".to_string(),
            args: vec!["-u".to_string(), script_path.to_string_lossy().to_string()],
            env: std::collections::BTreeMap::new(),
            secret_env_keys: Vec::new(),
            cwd: None,
        },
    };
    let started = tokio::time::Instant::now();
    let call_res = af_desk_server::mcp_marketplace_runtime::call_external_mcp_tool(
        &server,
        "hang",
        &json!({}),
        Duration::from_millis(500),
        4096,
    )
    .await;
    assert!(call_res.is_err());
    assert!(
        started.elapsed() < Duration::from_secs(5),
        "grandchild stderr hang took too long: {:?}",
        started.elapsed()
    );
    let pid_text = fs::read_to_string(&pid_file).expect("grandchild pid written");
    let pid: u32 = pid_text.trim().parse().expect("valid pid");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    while tokio::time::Instant::now() < deadline {
        let alive = std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success());
        if !alive {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    let still_alive = std::process::Command::new("kill")
        .args(["-0", &pid.to_string()])
        .status()
        .is_ok_and(|s| s.success());
    assert!(!still_alive, "grandchild pid {pid} survived reaping");
    srv_reap.shutdown();
}
