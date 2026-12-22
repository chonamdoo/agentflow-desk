use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::direct_api_binding::{
    DirectApiBindingStore, direct_api_fixed_host, direct_api_vault_ref,
};
use af_desk_db::write_usage::UsageInitiatorKind;
use af_desk_db::{
    DeskDb, DirectApiCallId, DirectApiCallLedger, DirectApiCallStatus, DirectApiReleaseReason,
    DirectApiReservation, DirectApiReserveOutcome, DirectApiTokenRates,
};
use af_policy::HostMode;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Mutex as AsyncMutex;

use super::executor::{
    DirectApiCallExecutor, DirectApiCapabilityGate, DirectApiExecutor, DirectApiExecutorConfig,
    DirectApiKeyProvider, ProductionCapabilityGate,
};
use super::pricing::{StaticDirectApiPricingCatalog, compute_max_reservation_micro_usd};
use super::transport::{
    DirectApiHttpRequest, DirectApiHttpResponse, DirectApiTransport, DirectApiTransportError,
    DirectApiTransportFuture, LoopbackDirectApiTransport, LoopbackTransportBuilder,
    build_auth_header, validate_target,
};
use super::types::{
    DirectApiCallContext, DirectApiCallOutcome, DirectApiError, DirectApiErrorDetails,
    DirectApiMessage, DirectApiRequest, DirectApiRuntime, DirectApiSecret, DirectApiStopReason,
    DirectApiToolDef, DirectApiToolResult,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

const SENTINEL_ANTHROPIC: &str = "sk-ant-test-sentinel-abc123";
const SENTINEL_OPENAI: &str = "sk-proj-test-sentinel-def456";
const SENTINEL_GOOGLE: &str = "AIzaTestSentinelXYZ789";
const SENTINEL_PROMPT: &str = "TOP_SECRET_PROMPT_SENTINEL_999";

fn sentinel_for(runtime: DirectApiRuntime) -> &'static str {
    match runtime {
        DirectApiRuntime::AnthropicMessages => SENTINEL_ANTHROPIC,
        DirectApiRuntime::OpenaiResponses => SENTINEL_OPENAI,
        DirectApiRuntime::GoogleGenerateContent => SENTINEL_GOOGLE,
    }
}

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-direct-api-test-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    std::fs::create_dir_all(&dir).expect("mkdir temp");
    dir
}

fn test_rates() -> DirectApiTokenRates {
    DirectApiTokenRates {
        rate_revision: 1,
        input_micro_usd_per_m: 1_000_000,
        cache_read_micro_usd_per_m: 100_000,
        cache_write_micro_usd_per_m: 1_200_000,
        output_micro_usd_per_m: 2_000_000,
        reasoning_micro_usd_per_m: 3_000_000,
    }
}

struct OpenGate;

impl DirectApiCapabilityGate for OpenGate {
    fn is_runtime_available(&self, _runtime: DirectApiRuntime) -> bool {
        true
    }
}

struct StaticKeys {
    keys: Mutex<HashMap<String, Option<String>>>,
}

impl StaticKeys {
    fn new(account_id: &str, key: &str) -> Self {
        let mut map = HashMap::new();
        map.insert(account_id.to_string(), Some(key.to_string()));
        Self {
            keys: Mutex::new(map),
        }
    }

    fn clear(&self, account_id: &str) {
        self.keys
            .lock()
            .expect("keys lock")
            .insert(account_id.to_string(), None);
    }
}

impl DirectApiKeyProvider for StaticKeys {
    fn load_verified_key(&self, account_id: &str) -> Result<DirectApiSecret, DirectApiError> {
        let guard = self.keys.lock().expect("keys lock");
        match guard.get(account_id).and_then(|v| v.as_deref()) {
            Some(key) => DirectApiSecret::new(key.to_string()),
            None => Err(DirectApiError::new(
                "account_unavailable",
                409,
                "Test key removed",
            )),
        }
    }
}

#[derive(Clone)]
struct RecordedRequest {
    uri: String,
    headers: Vec<(String, String)>,
    body: Value,
}

enum StubAction {
    Json { status: u16, body: Value },
    Redirect(String),
    Hang(Duration),
}

struct StubServer {
    addr: std::net::SocketAddr,
    requests: Arc<Mutex<Vec<RecordedRequest>>>,
    count: Arc<AtomicUsize>,
    task: tokio::task::JoinHandle<()>,
}

impl StubServer {
    async fn start(mut script: Vec<StubAction>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind stub");
        let addr = listener.local_addr().expect("stub addr");
        let requests = Arc::new(Mutex::new(Vec::new()));
        let count = Arc::new(AtomicUsize::new(0));
        script.reverse();
        let queue = Arc::new(Mutex::new(script));
        let req_store = Arc::clone(&requests);
        let req_count = Arc::clone(&count);
        let task = tokio::spawn(async move {
            loop {
                let Ok((stream, _)) = listener.accept().await else {
                    break;
                };
                let req_store = Arc::clone(&req_store);
                let req_count = Arc::clone(&req_count);
                let queue = Arc::clone(&queue);
                tokio::spawn(async move {
                    let io = TokioIo::new(stream);
                    let service = service_fn(move |req: Request<Incoming>| {
                        let req_store = Arc::clone(&req_store);
                        let req_count = Arc::clone(&req_count);
                        let queue = Arc::clone(&queue);
                        async move {
                            let uri = req.uri().to_string();
                            let headers = req
                                .headers()
                                .iter()
                                .map(|(k, v)| {
                                    (
                                        k.as_str().to_ascii_lowercase(),
                                        v.to_str().unwrap_or_default().to_string(),
                                    )
                                })
                                .collect();
                            let raw_body = req
                                .into_body()
                                .collect()
                                .await
                                .map(|c| c.to_bytes())
                                .unwrap_or_default();
                            let body = serde_json::from_slice(&raw_body).unwrap_or(Value::Null);
                            req_store.lock().expect("req lock").push(RecordedRequest {
                                uri,
                                headers,
                                body,
                            });
                            req_count.fetch_add(1, Ordering::SeqCst);
                            let action = queue.lock().expect("queue lock").pop();
                            match action {
                                Some(StubAction::Json { status, body }) => {
                                    let encoded = serde_json::to_vec(&body).expect("json");
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(
                                                StatusCode::from_u16(status)
                                                    .unwrap_or(StatusCode::OK),
                                            )
                                            .header("content-type", "application/json")
                                            .body(Full::new(bytes::Bytes::from(encoded)))
                                            .expect("resp"),
                                    )
                                }
                                Some(StubAction::Redirect(location)) => {
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(StatusCode::FOUND)
                                            .header("location", location)
                                            .body(Full::new(bytes::Bytes::new()))
                                            .expect("redirect"),
                                    )
                                }
                                Some(StubAction::Hang(duration)) => {
                                    tokio::time::sleep(duration).await;
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(StatusCode::OK)
                                            .body(Full::new(bytes::Bytes::from_static(b"{}")))
                                            .expect("late"),
                                    )
                                }
                                None => Ok::<_, std::convert::Infallible>(
                                    Response::builder()
                                        .status(StatusCode::INTERNAL_SERVER_ERROR)
                                        .body(Full::new(bytes::Bytes::from_static(b"{}")))
                                        .expect("empty"),
                                ),
                            }
                        }
                    });
                    let _ = http1::Builder::new().serve_connection(io, service).await;
                });
            }
        });
        Self {
            addr,
            requests,
            count,
            task,
        }
    }

    fn hits(&self) -> usize {
        self.count.load(Ordering::SeqCst)
    }

    fn recorded(&self) -> Vec<RecordedRequest> {
        self.requests.lock().expect("req lock").clone()
    }
}

impl Drop for StubServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn write_settings(data_dir: &Path, settings: &Value) {
    let encoded = serde_json::to_vec_pretty(settings).expect("encode settings");
    std::fs::write(data_dir.join("settings.json"), encoded).expect("write settings");
}

fn base_settings(runtime: DirectApiRuntime, model: &str, account_id: &str) -> Value {
    json!({
        "providers": {
            "disabled": [],
            "httpEndpointHosts": [direct_api_fixed_host(runtime.as_str()).expect("host")],
            "allowlist": [{
                "provider": runtime.as_str(),
                "model": model,
                "account": account_id,
            }],
        }
    })
}

struct Fixture {
    root: PathBuf,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    bot_id: String,
    account_id: String,
    model: String,
    runtime: DirectApiRuntime,
}

impl Fixture {
    fn new(label: &str, runtime: DirectApiRuntime, cap_micro_usd: i64) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        std::fs::create_dir_all(&data_dir).expect("mkdir data");
        let bot_id = "bot-direct-1".to_string();
        let account_id = "acc-direct-1".to_string();
        let model = match runtime {
            DirectApiRuntime::AnthropicMessages => "claude-test-model".to_string(),
            DirectApiRuntime::OpenaiResponses => "gpt-test-model".to_string(),
            DirectApiRuntime::GoogleGenerateContent => "gemini-test-model".to_string(),
        };
        write_settings(&data_dir, &base_settings(runtime, &model, &account_id));
        let db_path = data_dir.join("agentflow.db");
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&db_path, Some(&migrations)).expect("open db");
        let vault_ref = direct_api_vault_ref(&account_id);
        let now = chrono::Utc::now().timestamp_millis();
        let soul_sha = "a".repeat(64);
        let now_rfc = chrono::Utc::now().to_rfc3339();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, binding_generation, policy_epoch, created_at, updated_at) \
                 VALUES (?1, ?1, 'Direct Bot', 'primary', 'assistant', ?2, 'active', 1, 1, ?3, ?3)",
                af_desk_db::rusqlite::params![bot_id, soul_sha, now],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, vault_secret_ref, enabled, created_at, updated_at) \
                 VALUES (?1, ?2, 'Test Direct', 'api_key', 'host_default', ?3, 1, ?4, ?4)",
                af_desk_db::rusqlite::params![account_id, runtime.as_str(), vault_ref, now_rfc],
            )?;
            conn.execute(
                "INSERT INTO provider_account_key_generations (account_id, generation, registration_id) \
                 VALUES (?1, 1, 'reg-1')",
                af_desk_db::rusqlite::params![account_id],
            )?;
            Ok(())
        })
        .expect("seed bot/account");
        let auth = DeskDb::owner_authorization("desktop_owner:local").expect("owner auth");
        db.upsert_verified_direct_api_binding(
            "bind-direct-1",
            &json!({
                "harness": runtime.as_str(),
                "accountId": account_id,
                "model": model,
                "authMode": "vault_ref",
            }),
            &auth,
        )
        .expect("upsert binding");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET binding_id = 'bind-direct-1', binding_generation = 1 WHERE bot_id = ?1",
                [&bot_id],
            )?;
            Ok(())
        })
        .expect("attach binding");
        db.set_direct_api_budget(&bot_id, cap_micro_usd, true, 0)
            .expect("set budget");
        Self {
            root,
            data_dir,
            db: Arc::new(db),
            bot_id,
            account_id,
            model,
            runtime,
        }
    }

    fn context(&self, turn_id: &str, call_index: u32) -> DirectApiCallContext {
        DirectApiCallContext {
            bot_id: self.bot_id.clone(),
            turn_id: turn_id.to_string(),
            call_index,
            runtime: self.runtime,
            model: self.model.clone(),
            account_id: self.account_id.clone(),
            actor: "desktop_owner:local".to_string(),
            thread_id: Some("thread-1".to_string()),
            project_id: None,
            initiator_kind: UsageInitiatorKind::Owner,
            scope_paused: false,
            project_paused: false,
            preferred_harness: None,
            preferred_model: None,
            preferred_account_id: None,
            turn_pin: None,
        }
    }

    fn request(&self, max_output_tokens: u32) -> DirectApiRequest {
        DirectApiRequest {
            model: self.model.clone(),
            system: Some("You are helpful.".to_string()),
            messages: vec![DirectApiMessage::UserText(SENTINEL_PROMPT.to_string())],
            tools: vec![DirectApiToolDef {
                name: "lookup".to_string(),
                description: "Lookup data".to_string(),
                input_schema: json!({"type": "object", "properties": {}}),
            }],
            max_output_tokens,
            max_input_tokens: Some(1_000),
        }
    }

    fn executor(
        &self,
        transport: Arc<dyn DirectApiTransport>,
        keys: Arc<dyn DirectApiKeyProvider>,
    ) -> DirectApiCallExecutor {
        let catalog: StaticDirectApiPricingCatalog =
            [(self.runtime, self.model.clone(), test_rates())]
                .into_iter()
                .collect();
        DirectApiCallExecutor::from_config(DirectApiExecutorConfig {
            db: Arc::clone(&self.db),
            data_dir: self.data_dir.clone(),
            transport,
            pricing: Arc::new(catalog),
            keys,
            account_lock: Arc::new(AsyncMutex::new(())),
            host_mode: HostMode::Normal,
            capability_gate: Arc::new(OpenGate),
        })
    }

    fn db_contains_secret(&self, needle: &str) -> bool {
        self.db
            .with_conn(|conn| {
                for sql in [
                    "SELECT COUNT(*) FROM direct_api_call_reservations WHERE \
                     bot_id || turn_id || runtime || model || account_id LIKE ?1",
                    "SELECT COUNT(*) FROM direct_api_budgets WHERE bot_id LIKE ?1",
                    "SELECT COUNT(*) FROM usage_ledger WHERE \
                     session_id || turn_id || provider || model || COALESCE(account_id, '') LIKE ?1",
                ] {
                    let count: i64 =
                        conn.query_row(sql, [format!("%{needle}%")], |r| r.get(0))?;
                    if count > 0 {
                        return Ok(true);
                    }
                }
                Ok(false)
            })
            .expect("scan db")
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn happy_response(runtime: DirectApiRuntime) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "content": [{"type": "text", "text": "hello anthropic"}],
            "stop_reason": "end_turn",
            "usage": {
                "input_tokens": 100,
                "output_tokens": 50,
                "cache_read_input_tokens": 200,
                "cache_creation_input_tokens": 10
            }
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "content": [{"type": "output_text", "text": "hello openai"}]
            }],
            "usage": {
                "input_tokens": 300,
                "input_tokens_details": {"cached_tokens": 200},
                "output_tokens": 60,
                "output_tokens_details": {"reasoning_tokens": 10}
            }
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {"role": "model", "parts": [{"text": "hello google"}]}
            }],
            "usageMetadata": {
                "promptTokenCount": 300,
                "cachedContentTokenCount": 200,
                "candidatesTokenCount": 50,
                "thoughtsTokenCount": 10,
                "toolUsePromptTokenCount": 20
            }
        }),
    }
}

fn tool_use_response(runtime: DirectApiRuntime) -> Value {
    match runtime {
        DirectApiRuntime::AnthropicMessages => json!({
            "content": [{
                "type": "tool_use",
                "id": "call-1",
                "name": "lookup",
                "input": {"q": "status"}
            }],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 100, "output_tokens": 20}
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "status": "completed",
            "output": [{
                "type": "function_call",
                "call_id": "call-1",
                "name": "lookup",
                "arguments": "{\"q\":\"status\"}"
            }],
            "usage": {"input_tokens": 100, "output_tokens": 20}
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {"id": "call-1", "name": "lookup", "args": {"q": "status"}},
                        "thoughtSignature": "sig-in-memory"
                    }]
                }
            }],
            "usageMetadata": {"promptTokenCount": 100, "candidatesTokenCount": 20}
        }),
    }
}

fn expected_happy_charge(runtime: DirectApiRuntime) -> i64 {
    match runtime {
        DirectApiRuntime::AnthropicMessages => 232,
        DirectApiRuntime::OpenaiResponses => 250,
        DirectApiRuntime::GoogleGenerateContent => 270,
    }
}

fn header_value<'a>(req: &'a RecordedRequest, name: &str) -> Option<&'a str> {
    req.headers
        .iter()
        .find(|(k, _)| k == name)
        .map(|(_, v)| v.as_str())
}

#[test]
fn direct_api_production_capabilities_remain_disabled() {
    let gate = ProductionCapabilityGate;
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert!(
            !gate.is_runtime_available(runtime),
            "{} must remain disabled in #2420",
            runtime.as_str()
        );
    }
}

#[test]
fn direct_api_rejects_unpinned_hosts_downgrades_and_query_keys() {
    let google_host = direct_api_fixed_host(DirectApiRuntime::GoogleGenerateContent.as_str())
        .expect("google host");
    let allowed = vec![
        "api.anthropic.com".to_string(),
        "api.openai.com".to_string(),
        google_host.to_string(),
    ];
    let google_query_key =
        format!("https://{google_host}/v1beta/models/gemini-test:generateContent?key=secret");
    let google_traversal = format!("https://{google_host}/v1beta/models/../evil:generateContent");
    for (runtime, bad_url) in [
        (
            DirectApiRuntime::AnthropicMessages,
            "http://api.anthropic.com/v1/messages",
        ),
        (
            DirectApiRuntime::AnthropicMessages,
            "https://evil.example.com/v1/messages",
        ),
        (
            DirectApiRuntime::AnthropicMessages,
            "https://api.anthropic.com:8443/v1/messages",
        ),
        (
            DirectApiRuntime::AnthropicMessages,
            "https://user:pass@api.anthropic.com/v1/messages",
        ),
        (
            DirectApiRuntime::OpenaiResponses,
            "https://127.0.0.1/v1/responses",
        ),
        (
            DirectApiRuntime::OpenaiResponses,
            "https://api.openai.com/v1/responses#frag",
        ),
        (
            DirectApiRuntime::GoogleGenerateContent,
            google_query_key.as_str(),
        ),
        (
            DirectApiRuntime::GoogleGenerateContent,
            google_traversal.as_str(),
        ),
    ] {
        assert!(
            validate_target(runtime, bad_url, &allowed).is_err(),
            "expected rejection for {bad_url}"
        );
    }
    assert!(
        validate_target(
            DirectApiRuntime::AnthropicMessages,
            "https://api.anthropic.com/v1/messages",
            &[],
        )
        .is_err()
    );
    let non_loopback: std::net::SocketAddr = "93.184.216.34:443".parse().expect("addr");
    assert!(
        LoopbackDirectApiTransport::for_loopback(
            non_loopback,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .is_err()
    );
}

#[tokio::test]
async fn direct_api_all_three_adapters_reserve_dispatch_and_settle_exact_micro_usd() {
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        let fixture = Fixture::new(&format!("happy-{}", runtime.as_str()), runtime, 10_000);
        let stub = StubServer::start(vec![StubAction::Json {
            status: 200,
            body: happy_response(runtime),
        }])
        .await;
        let transport = Arc::new(
            LoopbackDirectApiTransport::for_loopback(
                stub.addr,
                Duration::from_secs(2),
                Duration::from_secs(2),
            )
            .expect("loopback"),
        );
        let sentinel = sentinel_for(runtime);
        let keys = Arc::new(StaticKeys::new(&fixture.account_id, sentinel));
        let executor = fixture.executor(transport, keys);
        let ctx = fixture.context("turn-1", 0);
        let req = fixture.request(200);
        let outcome = executor
            .execute(&ctx, &req, None)
            .await
            .expect("execute ok");
        let DirectApiCallOutcome::Executed { response, turn_pin } = outcome else {
            panic!("expected executed outcome for {}", runtime.as_str());
        };
        assert_eq!(response.stop_reason, DirectApiStopReason::EndTurn);
        assert_eq!(turn_pin.key_generation, 1);
        assert_eq!(stub.hits(), 1);
        let recorded = stub.recorded();
        let sent = &recorded[0];
        assert!(!sent.uri.contains("key="), "URI must never contain ?key=");
        match runtime {
            DirectApiRuntime::AnthropicMessages => {
                assert_eq!(sent.uri, "/v1/messages");
                assert_eq!(header_value(sent, "x-api-key"), Some(sentinel));
                assert_eq!(header_value(sent, "anthropic-version"), Some("2023-06-01"));
            }
            DirectApiRuntime::OpenaiResponses => {
                assert_eq!(sent.uri, "/v1/responses");
                assert_eq!(
                    header_value(sent, "authorization"),
                    Some(format!("Bearer {sentinel}").as_str())
                );
                assert_eq!(sent.body["store"], false);
            }
            DirectApiRuntime::GoogleGenerateContent => {
                assert_eq!(
                    sent.uri,
                    format!("/v1beta/models/{}:generateContent", fixture.model)
                );
                assert_eq!(header_value(sent, "x-goog-api-key"), Some(sentinel));
                assert!(header_value(sent, "authorization").is_none());
            }
        }
        let budget = fixture
            .db
            .direct_api_budget(&fixture.bot_id)
            .expect("budget");
        let expected = expected_happy_charge(runtime);
        assert_eq!(budget.settled_micro_usd, expected);
        assert_eq!(budget.reserved_micro_usd, 0);
        assert_eq!(budget.unknown_micro_usd, 0);
        assert_eq!(budget.remaining_micro_usd, 10_000 - expected);
        let ledger_count: i64 = fixture
            .db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT COUNT(*) FROM usage_ledger WHERE turn_id = 'turn-1:direct:0' AND source = 'direct_api'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("usage_ledger query");
        assert_eq!(ledger_count, 1);
        assert!(!fixture.db_contains_secret(sentinel));
        assert!(!fixture.db_contains_secret(SENTINEL_PROMPT));
        let duplicate = executor
            .execute(&ctx, &req, None)
            .await
            .expect("duplicate replay");
        assert!(matches!(duplicate, DirectApiCallOutcome::Replayed(_)));
        assert_eq!(stub.hits(), 1);
    }
}

#[tokio::test]
async fn direct_api_multi_call_turn_reevaluates_pin_rotation_estop_and_budget() {
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        let fixture = Fixture::new(&format!("multi-{}", runtime.as_str()), runtime, 10_000);
        let stub = StubServer::start(vec![
            StubAction::Json {
                status: 200,
                body: tool_use_response(runtime),
            },
            StubAction::Json {
                status: 200,
                body: happy_response(runtime),
            },
        ])
        .await;
        let transport = Arc::new(
            LoopbackDirectApiTransport::for_loopback(
                stub.addr,
                Duration::from_secs(2),
                Duration::from_secs(2),
            )
            .expect("loopback"),
        );
        let keys = Arc::new(StaticKeys::new(&fixture.account_id, sentinel_for(runtime)));
        let executor = fixture.executor(transport, keys);
        let ctx0 = fixture.context("turn-multi", 0);
        let req0 = fixture.request(200);
        let DirectApiCallOutcome::Executed { response, turn_pin } =
            executor.execute(&ctx0, &req0, None).await.expect("call 0")
        else {
            panic!("expected executed call 0");
        };
        assert_eq!(response.stop_reason, DirectApiStopReason::ToolUse);
        assert_eq!(response.tool_calls.len(), 1);
        let mut ctx1 = fixture.context("turn-multi", 1);
        ctx1.turn_pin = Some(turn_pin);
        let mut req1 = fixture.request(200);
        req1.messages.push(DirectApiMessage::Assistant {
            text: response.text,
            tool_calls: response.tool_calls.clone(),
            provider_payload: response.provider_payload,
        });
        req1.messages
            .push(DirectApiMessage::ToolResults(vec![DirectApiToolResult {
                call_id: response.tool_calls[0].id.clone(),
                name: response.tool_calls[0].name.clone(),
                content: "ok".to_string(),
            }]));
        let DirectApiCallOutcome::Executed {
            response: resp1, ..
        } = executor.execute(&ctx1, &req1, None).await.expect("call 1")
        else {
            panic!("expected executed call 1");
        };
        assert_eq!(resp1.stop_reason, DirectApiStopReason::EndTurn);
        assert_eq!(stub.hits(), 2);
    }

    let fixture = Fixture::new("rot", DirectApiRuntime::AnthropicMessages, 10_000);
    let stub = StubServer::start(vec![
        StubAction::Json {
            status: 200,
            body: tool_use_response(DirectApiRuntime::AnthropicMessages),
        },
        StubAction::Json {
            status: 200,
            body: happy_response(DirectApiRuntime::AnthropicMessages),
        },
    ])
    .await;
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_ANTHROPIC));
    let executor = fixture.executor(transport, keys);
    let DirectApiCallOutcome::Executed { turn_pin, .. } = executor
        .execute(&fixture.context("turn-rot", 0), &fixture.request(200), None)
        .await
        .expect("call 0")
    else {
        panic!("expected call 0");
    };
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_account_key_generations SET generation = 2 WHERE account_id = ?1",
                [&fixture.account_id],
            )?;
            Ok(())
        })
        .expect("rotate key_generation");
    let mut ctx1 = fixture.context("turn-rot", 1);
    ctx1.turn_pin = Some(turn_pin.clone());
    let err = executor
        .execute(&ctx1, &fixture.request(200), None)
        .await
        .expect_err("rotation must block call 1");
    assert_eq!(err.code(), "binding_changed");
    assert_eq!(stub.hits(), 1);

    let fixture2 = Fixture::new("estop", DirectApiRuntime::OpenaiResponses, 10_000);
    let stub2 = StubServer::start(vec![
        StubAction::Json {
            status: 200,
            body: tool_use_response(DirectApiRuntime::OpenaiResponses),
        },
        StubAction::Json {
            status: 200,
            body: happy_response(DirectApiRuntime::OpenaiResponses),
        },
    ])
    .await;
    let transport2 = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub2.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys2 = Arc::new(StaticKeys::new(&fixture2.account_id, SENTINEL_OPENAI));
    let executor2 = fixture2.executor(transport2, keys2);
    let DirectApiCallOutcome::Executed { turn_pin: pin2, .. } = executor2
        .execute(
            &fixture2.context("turn-estop", 0),
            &fixture2.request(200),
            None,
        )
        .await
        .expect("call 0")
    else {
        panic!("expected call 0");
    };
    fixture2
        .db
        .set_estop_with_expired_approvals(true)
        .expect("estop on");
    let mut ctx_estop = fixture2.context("turn-estop", 1);
    ctx_estop.turn_pin = Some(pin2.clone());
    let err = executor2
        .execute(&ctx_estop, &fixture2.request(200), None)
        .await
        .expect_err("estop on must block");
    assert_eq!(err.code(), "estop_active");
    fixture2
        .db
        .set_estop_with_expired_approvals(false)
        .expect("estop off");
    let err = executor2
        .execute(&ctx_estop, &fixture2.request(200), None)
        .await
        .expect_err("epoch bump must block");
    assert_eq!(err.code(), "binding_changed");
    assert_eq!(stub2.hits(), 1);
}

#[tokio::test]
async fn direct_api_redirect_and_post_dispatch_failures_retain_ceiling_without_retry() {
    let redirect_target = StubServer::start(vec![]).await;
    let redirect_url = format!("http://{}/steal", redirect_target.addr);
    let primary = StubServer::start(vec![
        StubAction::Redirect(redirect_url),
        StubAction::Json {
            status: 401,
            body: json!({"error": format!("bad key {SENTINEL_GOOGLE} {SENTINEL_PROMPT}")}),
        },
        StubAction::Json {
            status: 200,
            body: json!({"candidates": []}),
        },
        StubAction::Hang(Duration::from_secs(2)),
    ])
    .await;
    let fixture = Fixture::new(
        "fail-matrix",
        DirectApiRuntime::GoogleGenerateContent,
        50_000,
    );
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            primary.addr,
            Duration::from_millis(200),
            Duration::from_millis(200),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_GOOGLE));
    let executor = fixture.executor(transport, keys);
    for (idx, expected_code) in [
        ("t-redir", "direct_api_redirect_forbidden"),
        ("t-401", "direct_api_auth_failed"),
        ("t-usage", "direct_api_invalid_response"),
        ("t-timeout", "direct_api_transport_error"),
    ] {
        let err = executor
            .execute(&fixture.context(idx, 0), &fixture.request(200), None)
            .await
            .expect_err("failure expected");
        assert_eq!(err.code(), expected_code, "turn {idx}");
        let msg = format!("{err} {err:?}");
        assert!(!msg.contains(SENTINEL_GOOGLE));
        assert!(!msg.contains(SENTINEL_PROMPT));
        let rec = fixture
            .db
            .direct_api_call(&DirectApiCallId {
                bot_id: fixture.bot_id.clone(),
                turn_id: idx.to_string(),
                call_index: 0,
            })
            .expect("call lookup")
            .expect("record exists");
        assert_eq!(rec.status, DirectApiCallStatus::UnknownOutcome);
    }
    assert_eq!(primary.hits(), 4);
    assert_eq!(redirect_target.hits(), 0);
    let budget = fixture
        .db
        .direct_api_budget(&fixture.bot_id)
        .expect("budget");
    assert_eq!(budget.reserved_micro_usd, 0);
    assert!(budget.unknown_micro_usd > 0);
    assert!(!fixture.db_contains_secret(SENTINEL_GOOGLE));
    assert!(!fixture.db_contains_secret(SENTINEL_PROMPT));
}

#[tokio::test]
async fn direct_api_pre_dispatch_release_and_overrun_lock_and_boot_reconcile() {
    let fixture = Fixture::new("pre-rel", DirectApiRuntime::AnthropicMessages, 10_000);
    let stub = StubServer::start(vec![]).await;
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_ANTHROPIC));
    keys.clear(&fixture.account_id);
    let executor = fixture.executor(transport, keys);
    let err = executor
        .execute(&fixture.context("t-rel", 0), &fixture.request(200), None)
        .await
        .expect_err("missing key pre-dispatch");
    assert_eq!(err.code(), "account_unavailable");
    assert_eq!(stub.hits(), 0);
    let rec = fixture
        .db
        .direct_api_call(&DirectApiCallId {
            bot_id: fixture.bot_id.clone(),
            turn_id: "t-rel".to_string(),
            call_index: 0,
        })
        .expect("call lookup")
        .expect("record");
    assert_eq!(rec.status, DirectApiCallStatus::Released);
    assert_eq!(
        rec.release_reason,
        Some(DirectApiReleaseReason::NeverAttempted)
    );
    let budget = fixture
        .db
        .direct_api_budget(&fixture.bot_id)
        .expect("budget");
    assert_eq!(budget.remaining_micro_usd, 10_000);

    let fixture_ov = Fixture::new("overrun", DirectApiRuntime::OpenaiResponses, 10_000);
    let stub_ov = StubServer::start(vec![StubAction::Json {
        status: 200,
        body: json!({
            "status": "completed",
            "output": [{"type": "message", "content": [{"type": "output_text", "text": "huge"}]}],
            "usage": {"input_tokens": 50000, "output_tokens": 5000}
        }),
    }])
    .await;
    let transport_ov = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub_ov.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys_ov = Arc::new(StaticKeys::new(&fixture_ov.account_id, SENTINEL_OPENAI));
    let executor_ov = fixture_ov.executor(transport_ov, keys_ov);
    let outcome = executor_ov
        .execute(
            &fixture_ov.context("t-over", 0),
            &fixture_ov.request(200),
            None,
        )
        .await
        .expect("overrun handled");
    assert!(matches!(outcome, DirectApiCallOutcome::OverrunLocked(_)));
    let budget_ov = fixture_ov
        .db
        .direct_api_budget(&fixture_ov.bot_id)
        .expect("budget");
    assert!(budget_ov.budget_locked);
    let blocked = executor_ov
        .execute(
            &fixture_ov.context("t-after-lock", 0),
            &fixture_ov.request(200),
            None,
        )
        .await
        .expect_err("locked budget must block");
    assert_eq!(blocked.code(), "direct_api_budget_unavailable");
    assert_eq!(stub_ov.hits(), 1);

    let pending_id = DirectApiCallId {
        bot_id: fixture.bot_id.clone(),
        turn_id: "t-boot".to_string(),
        call_index: 0,
    };
    let reserved = fixture
        .db
        .reserve_direct_api_call(&DirectApiReservation {
            id: pending_id.clone(),
            runtime: fixture.runtime.as_str().to_string(),
            model: fixture.model.clone(),
            account_id: fixture.account_id.clone(),
            binding_generation: 1,
            key_generation: 1,
            estop_epoch: 0,
            rate_revision: 1,
            reserved_micro_usd: 500,
        })
        .expect("reserve");
    assert!(matches!(reserved, DirectApiReserveOutcome::Fresh(_)));
    assert_eq!(
        fixture
            .db
            .reconcile_direct_api_calls_on_boot()
            .expect("reconcile"),
        1
    );
    let reconciled = fixture
        .db
        .direct_api_call(&pending_id)
        .expect("lookup")
        .expect("exists");
    assert_eq!(reconciled.status, DirectApiCallStatus::UnknownOutcome);
    let secret = DirectApiSecret::new(SENTINEL_ANTHROPIC.to_string()).expect("secret");
    assert_eq!(format!("{secret}"), "[REDACTED]");
    assert_eq!(format!("{secret:?}"), "[REDACTED]");
    let auth = build_auth_header(DirectApiRuntime::AnthropicMessages, secret);
    assert!(!format!("{auth:?}").contains(SENTINEL_ANTHROPIC));
    let req_dbg = format!("{:?}", fixture.request(100));
    assert!(!req_dbg.contains(SENTINEL_PROMPT));
    let allowed_hosts = vec!["api.anthropic.com".to_string()];
    let target = validate_target(
        DirectApiRuntime::AnthropicMessages,
        "https://api.anthropic.com/v1/messages",
        &allowed_hosts,
    )
    .expect("target");
    let http_req = DirectApiHttpRequest {
        target,
        auth,
        body: b"secret-body".to_vec(),
        extra_headers: vec![],
    };
    assert!(!format!("{http_req:?}").contains(SENTINEL_ANTHROPIC));
    struct UnusedTransport;
    impl DirectApiTransport for UnusedTransport {
        fn send(&self, _request: &DirectApiHttpRequest) -> DirectApiTransportFuture<'_> {
            Box::pin(async {
                Err(DirectApiTransportError::PreDispatch(DirectApiError::new(
                    "unused", 500, "unused",
                )))
            })
        }
    }
    let _ = UnusedTransport;
    let _ = DirectApiHttpResponse {
        status: 200,
        body: vec![],
    };
    assert!(compute_max_reservation_micro_usd(100, Some(500), 200, &test_rates()).is_ok());
}

#[tokio::test]
async fn direct_api_policy_order_revocation_budget_and_parser_bounds() {
    let fixture = Fixture::new("policy-order", DirectApiRuntime::AnthropicMessages, 10_000);
    let stub = StubServer::start(vec![
        StubAction::Json {
            status: 200,
            body: tool_use_response(DirectApiRuntime::AnthropicMessages),
        },
        StubAction::Json {
            status: 500,
            body: json!({"error": SENTINEL_ANTHROPIC}),
        },
        StubAction::Json {
            status: 200,
            body: json!({"not": "valid"}),
        },
    ])
    .await;
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_ANTHROPIC));
    let executor = fixture.executor(transport, keys);

    let mut non_owner = fixture.context("t-nonowner", 0);
    non_owner.actor = "mobile:standard".to_string();
    let err = executor
        .execute(&non_owner, &fixture.request(200), None)
        .await
        .expect_err("non-owner denied");
    assert_eq!(err.code(), "direct_api_owner_only_required");
    assert_eq!(stub.hits(), 0);

    write_settings(
        &fixture.data_dir,
        &json!({"providers": {"disabled": [], "httpEndpointHosts": [], "allowlist": []}}),
    );
    let err = executor
        .execute(&fixture.context("t-nohost", 0), &fixture.request(200), None)
        .await
        .expect_err("empty hosts denied");
    assert_eq!(err.code(), "direct_api_host_not_allowed");
    assert_eq!(stub.hits(), 0);

    write_settings(
        &fixture.data_dir,
        &json!({
            "providers": {
                "disabled": ["anthropic-messages"],
                "httpEndpointHosts": [],
                "allowlist": []
            }
        }),
    );
    let err = executor
        .execute(
            &fixture.context("t-disabled", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("disabled before host");
    assert_eq!(err.code(), "provider_disabled");
    assert_eq!(stub.hits(), 0);

    write_settings(
        &fixture.data_dir,
        &base_settings(fixture.runtime, &fixture.model, &fixture.account_id),
    );
    let DirectApiCallOutcome::Executed { turn_pin, .. } = executor
        .execute(&fixture.context("t-follow", 0), &fixture.request(200), None)
        .await
        .expect("call 0 ok")
    else {
        panic!("expected call 0 executed");
    };

    write_settings(
        &fixture.data_dir,
        &json!({
            "providers": {
                "disabled": [],
                "httpEndpointHosts": [direct_api_fixed_host(fixture.runtime.as_str()).expect("host")],
                "allowlist": []
            }
        }),
    );
    let mut ctx1 = fixture.context("t-follow", 1);
    ctx1.turn_pin = Some(turn_pin.clone());
    let err = executor
        .execute(&ctx1, &fixture.request(200), None)
        .await
        .expect_err("allowlist removal blocks call 1");
    assert_eq!(err.code(), "model_not_allowed");
    assert_eq!(stub.hits(), 1);

    write_settings(
        &fixture.data_dir,
        &base_settings(fixture.runtime, &fixture.model, &fixture.account_id),
    );
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_account_key_generations SET registration_id = NULL WHERE account_id = ?1",
                [&fixture.account_id],
            )?;
            Ok(())
        })
        .expect("revoke key");
    let err = executor
        .execute(&ctx1, &fixture.request(200), None)
        .await
        .expect_err("revoked key blocks call 1");
    assert_eq!(err.code(), "binding_changed");
    assert_eq!(stub.hits(), 1);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_account_key_generations SET registration_id = 'reg-1' WHERE account_id = ?1",
                [&fixture.account_id],
            )?;
            Ok(())
        })
        .expect("restore key");
    for (tid, code) in [
        ("t-500", "direct_api_provider_error"),
        ("t-bad", "direct_api_invalid_response"),
    ] {
        let err = executor
            .execute(&fixture.context(tid, 0), &fixture.request(200), None)
            .await
            .expect_err("post-dispatch failure");
        assert_eq!(err.code(), code);
        let rec = fixture
            .db
            .direct_api_call(&DirectApiCallId {
                bot_id: fixture.bot_id.clone(),
                turn_id: tid.to_string(),
                call_index: 0,
            })
            .expect("call lookup")
            .expect("exists");
        assert_eq!(rec.status, DirectApiCallStatus::UnknownOutcome);
    }
    assert_eq!(stub.hits(), 3);

    let err = executor
        .execute(
            &fixture.context("t-budget", 0),
            &fixture.request(5_000),
            None,
        )
        .await
        .expect_err("exceeds remaining budget");
    assert_eq!(err.code(), "direct_api_budget_exceeded");
    assert_eq!(stub.hits(), 3);

    let bad_openai = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "status": "completed",
            "output": [],
            "usage": {
                "input_tokens": 10,
                "input_tokens_details": {"cached_tokens": 11},
                "output_tokens": 5
            }
        }))
        .expect("json"),
    };
    assert!(super::openai_responses::parse_response(&bad_openai).is_err());

    let bad_google = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{"finishReason": "STOP", "content": {"parts": []}}],
            "usageMetadata": {
                "promptTokenCount": 5,
                "cachedContentTokenCount": 6,
                "candidatesTokenCount": 1
            }
        }))
        .expect("json"),
    };
    assert!(super::google_generate_content::parse_response(&bad_google).is_err());

    let bad_anthropic = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "content": [],
            "stop_reason": "end_turn",
            "usage": {"input_tokens": -1, "output_tokens": 1}
        }))
        .expect("json"),
    };
    assert!(super::anthropic_messages::parse_response(&bad_anthropic).is_err());
    assert!(compute_max_reservation_micro_usd(10, Some(100), 0, &test_rates()).is_err());
    assert!(compute_max_reservation_micro_usd(10, Some(5), 100, &test_rates()).is_err());
    assert_eq!(
        compute_max_reservation_micro_usd(10, Some(1_000), 1_000, &test_rates()).expect("ceiling"),
        4_200
    );
}
