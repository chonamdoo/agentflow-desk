use std::collections::HashMap;
use std::net::{IpAddr, SocketAddr};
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
use af_vault::keychain_file::KeychainOnlyFile;
use af_vault::keystore::{InMemoryKeyStore, MasterKeyStore};
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::{Mutex as AsyncMutex, Notify, watch};

use super::executor::{
    DirectApiCallExecutor, DirectApiCapabilityGate, DirectApiExecutor, DirectApiExecutorConfig,
    DirectApiKeyFuture, DirectApiKeyProvider, ProductionCapabilityGate, VaultDirectApiKeyProvider,
};
use super::pricing::{StaticDirectApiPricingCatalog, compute_max_reservation_micro_usd};
use super::transport::{
    DirectApiHttpRequest, DirectApiHttpResponse, DirectApiTransportBuilder,
    LoopbackDirectApiTransport, LoopbackTransportBuilder, MAX_RESPONSE_BODY_BYTES,
    ReqwestDirectApiTransport, build_auth_header, is_disallowed_ip, validate_target,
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

fn all_runtimes_catalog() -> StaticDirectApiPricingCatalog {
    [
        (DirectApiRuntime::AnthropicMessages, "claude-test-model"),
        (DirectApiRuntime::OpenaiResponses, "gpt-5"),
        (DirectApiRuntime::GoogleGenerateContent, "gemini-2.5-flash"),
    ]
    .into_iter()
    .map(|(runtime, model)| (runtime, model.to_string(), test_rates()))
    .collect()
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
    fn load_verified_key<'a>(&'a self, account_id: &'a str) -> DirectApiKeyFuture<'a> {
        let account_id = account_id.to_string();
        Box::pin(async move {
            let guard = self.keys.lock().expect("keys lock");
            match guard.get(&account_id).and_then(|v| v.as_deref()) {
                Some(key) => DirectApiSecret::new(key.to_string()),
                None => Err(DirectApiError::new(
                    "account_unavailable",
                    409,
                    "Test key removed",
                )),
            }
        })
    }
}

struct HookKeys {
    key: String,
    entered: Arc<Notify>,
    proceed: Arc<Notify>,
}

impl DirectApiKeyProvider for HookKeys {
    fn load_verified_key<'a>(&'a self, _account_id: &'a str) -> DirectApiKeyFuture<'a> {
        let key = self.key.clone();
        let entered = Arc::clone(&self.entered);
        let proceed = Arc::clone(&self.proceed);
        Box::pin(async move {
            entered.notify_one();
            proceed.notified().await;
            DirectApiSecret::new(key)
        })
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
    RawBytes { status: u16, body: Vec<u8> },
    Redirect(String),
    Hang(Duration),
}

struct StubServer {
    addr: SocketAddr,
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
                                Some(StubAction::RawBytes { status, body }) => {
                                    Ok::<_, std::convert::Infallible>(
                                        Response::builder()
                                            .status(
                                                StatusCode::from_u16(status)
                                                    .unwrap_or(StatusCode::OK),
                                            )
                                            .header("content-type", "application/json")
                                            .body(Full::new(bytes::Bytes::from(body)))
                                            .expect("raw resp"),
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
        transport: Arc<dyn super::transport::DirectApiTransport>,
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
            "content": [
                {"type": "thinking", "thinking": "internal thought", "signature": "sig-a"},
                {
                    "type": "tool_use",
                    "id": "call-1",
                    "name": "lookup",
                    "input": {"q": "status"}
                }
            ],
            "stop_reason": "tool_use",
            "usage": {"input_tokens": 100, "output_tokens": 20}
        }),
        DirectApiRuntime::OpenaiResponses => json!({
            "status": "completed",
            "output": [
                {"type": "reasoning", "id": "rs-1", "encrypted_content": "enc-blob"},
                {
                    "type": "function_call",
                    "call_id": "call-1",
                    "name": "lookup",
                    "arguments": "{\"q\":\"status\"}"
                }
            ],
            "usage": {"input_tokens": 100, "output_tokens": 20}
        }),
        DirectApiRuntime::GoogleGenerateContent => json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [{
                        "functionCall": {"name": "lookup", "args": {"q": "status"}},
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
fn direct_api_production_capabilities_fail_closed_without_probe_and_open_when_ready() {
    let gate = ProductionCapabilityGate;
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert!(
            !gate.is_runtime_available(runtime),
            "{} must fail closed without a live probe",
            runtime.as_str()
        );
    }
    let state = super::DirectApiRuntimeState::default();
    let dir = temp_dir("cap-state");
    let db = DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let ks: Arc<dyn MasterKeyStore> = Arc::new(InMemoryKeyStore::new());
    let before = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let before_ctx = crate::capability::ProbeCtx::default().with_direct_api(before);
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert_eq!(
            crate::capability::capability_state(runtime.capability(), &before_ctx),
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        );
        state.set_test_runtime_enabled(runtime, true);
    }
    let missing_dep = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let missing_dep_ctx = crate::capability::ProbeCtx::default().with_direct_api(missing_dep);
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        let expected = if runtime == DirectApiRuntime::AnthropicMessages {
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        } else {
            crate::capability::State::Unavailable(crate::capability::Reason::MissingDependency)
        };
        assert_eq!(
            crate::capability::capability_state(runtime.capability(), &missing_dep_ctx),
            expected,
            "{runtime:?}"
        );
        state.set_test_runtime_enabled(runtime, false);
    }
    state.mark_boot_reconciled(true);
    state.refresh_schema_ready(&db);
    let unapproved = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let unapproved_ctx = crate::capability::ProbeCtx::default().with_direct_api(unapproved);
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert_eq!(
            crate::capability::capability_state(runtime.capability(), &unapproved_ctx),
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        );
        state.set_test_runtime_enabled(runtime, true);
    }
    let default_ready = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let default_ready_ctx = crate::capability::ProbeCtx::default().with_direct_api(default_ready);
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::AnthropicMessages.capability(),
            &default_ready_ctx
        ),
        crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
    );
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::OpenaiResponses.capability(),
            &default_ready_ctx
        ),
        crate::capability::State::Available
    );
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::GoogleGenerateContent.capability(),
            &default_ready_ctx
        ),
        crate::capability::State::Available
    );
    state.set_test_pricing(Arc::new(all_runtimes_catalog()));
    let ready = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let ready_ctx = crate::capability::ProbeCtx::default().with_direct_api(ready);
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert_eq!(
            crate::capability::capability_state(runtime.capability(), &ready_ctx),
            crate::capability::State::Available
        );
    }
    state.set_test_pricing(Arc::new(StaticDirectApiPricingCatalog::default()));
    let empty_pricing = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let empty_pricing_ctx = crate::capability::ProbeCtx::default().with_direct_api(empty_pricing);
    for runtime in [
        DirectApiRuntime::AnthropicMessages,
        DirectApiRuntime::OpenaiResponses,
        DirectApiRuntime::GoogleGenerateContent,
    ] {
        assert_eq!(
            crate::capability::capability_state(runtime.capability(), &empty_pricing_ctx),
            crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
        );
    }
    state.set_test_pricing(Arc::new(all_runtimes_catalog()));
    state.set_test_runtime_enabled(DirectApiRuntime::OpenaiResponses, false);
    let one_off = state.probe_snapshot(Some(&db), Some(&dir), Some(Arc::clone(&ks)));
    let one_off_ctx = crate::capability::ProbeCtx::default().with_direct_api(one_off);
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::OpenaiResponses.capability(),
            &one_off_ctx
        ),
        crate::capability::State::Unavailable(crate::capability::Reason::Disabled)
    );
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::AnthropicMessages.capability(),
            &one_off_ctx
        ),
        crate::capability::State::Available
    );
    assert_eq!(
        crate::capability::capability_state(
            DirectApiRuntime::GoogleGenerateContent.capability(),
            &one_off_ctx
        ),
        crate::capability::State::Available
    );
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn openai_responses_include_encrypted_reasoning_only_when_needed() {
    let non_reasoning = DirectApiRequest {
        model: "gpt-4.1".to_string(),
        system: None,
        messages: vec![DirectApiMessage::UserText("hello".to_string())],
        tools: Vec::new(),
        max_output_tokens: 64,
        max_input_tokens: None,
    };
    let encoded: Value =
        serde_json::from_slice(&super::openai_responses::encode_request(&non_reasoning).unwrap())
            .expect("json");
    assert!(encoded.get("include").is_none(), "{encoded}");

    let reasoning_model = DirectApiRequest {
        model: "gpt-5-mini".to_string(),
        ..non_reasoning.clone()
    };
    let encoded: Value =
        serde_json::from_slice(&super::openai_responses::encode_request(&reasoning_model).unwrap())
            .expect("json");
    assert_eq!(encoded["include"], json!(["reasoning.encrypted_content"]));

    let with_reasoning_item = DirectApiRequest {
        model: "gpt-4.1".to_string(),
        messages: vec![
            DirectApiMessage::UserText("hello".to_string()),
            DirectApiMessage::Assistant {
                text: String::new(),
                tool_calls: Vec::new(),
                provider_payload: Some(json!([{
                    "type": "reasoning",
                    "encrypted_content": "enc-blob"
                }])),
            },
        ],
        ..non_reasoning
    };
    let encoded: Value = serde_json::from_slice(
        &super::openai_responses::encode_request(&with_reasoning_item).unwrap(),
    )
    .expect("json");
    assert_eq!(encoded["include"], json!(["reasoning.encrypted_content"]));
}

#[test]
fn policy_shadow_blocks_default_model_and_backups_for_direct_api() {
    let settings = json!({
        "providers": {
            "defaultModels": { "openai-responses": "gpt-5-mini" },
            "failover": { "openai-responses": { "autoSwitch": true } },
            "allowlist": [{ "provider": "openai-responses", "model": "gpt-5", "account": "acc-1" }]
        }
    });
    let input = crate::policy_shadow::build_model_resolution_input(
        &settings,
        "openai-responses",
        None,
        Some("acc-1"),
        false,
        vec![af_policy::AccountCandidate {
            account: "acc-backup".to_string(),
            ready: true,
        }],
    );
    assert_eq!(input.default_model, None);
    assert!(!input.backup_switch_enabled);
    assert!(input.backup_accounts.is_empty());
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
    let non_loopback: SocketAddr = "93.184.216.34:443".parse().expect("addr");
    assert!(
        LoopbackDirectApiTransport::for_loopback(
            non_loopback,
            Duration::from_secs(1),
            Duration::from_secs(1),
        )
        .is_err()
    );
    assert!(
        ReqwestDirectApiTransport::with_timeouts(Duration::from_secs(2), Duration::from_secs(5))
            .is_ok()
    );
    for ip_str in [
        "127.0.0.1",
        "10.0.0.1",
        "172.16.0.1",
        "192.168.1.1",
        "169.254.169.254",
        "100.64.0.1",
        "0.0.0.0",
        "::1",
        "fe80::1",
        "fc00::1",
        "::ffff:127.0.0.1",
    ] {
        let ip: IpAddr = ip_str.parse().expect("ip");
        assert!(is_disallowed_ip(ip), "{ip_str} must be disallowed");
    }
    let public_ip: IpAddr = "93.184.216.34".parse().expect("public ip");
    assert!(!is_disallowed_ip(public_ip));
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
                assert!(sent.body.get("include").is_none(), "{}", sent.body);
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
async fn direct_api_multi_call_turn_reevaluates_wire_replay_rotation_and_estop() {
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
                wire_id: response.tool_calls[0].wire_id.clone(),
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
        let second = &stub.recorded()[1].body;
        match runtime {
            DirectApiRuntime::AnthropicMessages => {
                assert_eq!(second["messages"][1]["content"][0]["type"], "thinking");
                assert_eq!(second["messages"][1]["content"][0]["signature"], "sig-a");
            }
            DirectApiRuntime::OpenaiResponses => {
                assert_eq!(second["include"], json!(["reasoning.encrypted_content"]));
                assert_eq!(second["input"][1]["encrypted_content"], "enc-blob");
            }
            DirectApiRuntime::GoogleGenerateContent => {
                assert!(
                    second["contents"][2]["parts"][0]["functionResponse"]
                        .get("id")
                        .is_none(),
                    "synthetic local id must never be emitted on Google wire"
                );
            }
        }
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
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = ?1",
                [&fixture2.bot_id],
            )?;
            Ok(())
        })
        .expect("pause bot");
    let mut ctx_estop = fixture2.context("turn-estop", 1);
    ctx_estop.turn_pin = Some(pin2.clone());
    let err = executor2
        .execute(&ctx_estop, &fixture2.request(200), None)
        .await
        .expect_err("paused bot must block call 1");
    assert_eq!(err.code(), "scope_paused");
    fixture2
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = ?1",
                [&fixture2.bot_id],
            )?;
            Ok(())
        })
        .expect("resume bot");
    fixture2
        .db
        .set_estop_with_expired_approvals(true)
        .expect("estop on");
    let err = executor2
        .execute(&ctx_estop, &fixture2.request(200), None)
        .await
        .expect_err("estop on must block");
    assert_eq!(err.code(), "estop_active");
    assert_eq!(err.http_status(), 403);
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
    let oversized = vec![b'a'; MAX_RESPONSE_BODY_BYTES + 16];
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
        StubAction::RawBytes {
            status: 200,
            body: oversized,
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
            Duration::from_millis(300),
            Duration::from_millis(300),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_GOOGLE));
    let executor = fixture.executor(transport, keys);
    for (idx, expected_code, expected_status) in [
        ("t-redir", "direct_api_redirect_forbidden", 502),
        ("t-401", "direct_api_auth_failed", 502),
        ("t-usage", "direct_api_invalid_response", 502),
        ("t-huge", "direct_api_invalid_response", 502),
        ("t-timeout", "direct_api_transport_error", 502),
    ] {
        let err = executor
            .execute(&fixture.context(idx, 0), &fixture.request(200), None)
            .await
            .expect_err("failure expected");
        assert_eq!(err.code(), expected_code, "turn {idx}");
        assert_eq!(err.http_status(), expected_status, "turn {idx}");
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
    assert_eq!(primary.hits(), 5);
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
async fn direct_api_pre_dispatch_release_overrun_lock_and_server_boot_reconcile() {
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
    let lock_home = fixture.root.join("lock");
    let cfg = crate::config::Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        version: "0.7.14-direct-api-boot".to_string(),
        host_mode: HostMode::Normal,
        attach_port: None,
        headless_host: true,
        instance_id: "inst-direct-api-boot".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home,
        data_dir: Some(fixture.data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
    let state = crate::server::ServerState::from_config(cfg, 0, None)
        .await
        .expect("server boot");
    state.release_lock();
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
        &json!({
            "providers": {
                "disabled": [],
                "httpEndpointHosts": [direct_api_fixed_host(fixture.runtime.as_str()).expect("host")],
                "allowlist": []
            }
        }),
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
        .expect("remove key before call 0");
    let err = executor
        .execute(
            &fixture.context("t-allow-before-acct", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("allowlist must precede account_unavailable on call 0");
    assert_eq!(err.code(), "model_not_allowed");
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

    let incomplete_openai = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "max_output_tokens"},
            "output": [{
                "type": "function_call",
                "call_id": "call-trunc",
                "name": "lookup",
                "arguments": "{\"q\":\"trun"
            }],
            "usage": {"input_tokens": 12, "output_tokens": 40}
        }))
        .expect("json"),
    };
    let parsed_inc =
        super::openai_responses::parse_response(&incomplete_openai).expect("incomplete settles");
    assert_eq!(parsed_inc.stop_reason, DirectApiStopReason::Incomplete);
    assert_eq!(
        parsed_inc.stop_reason_detail.as_deref(),
        Some("max_output_tokens")
    );
    assert!(parsed_inc.tool_calls.is_empty());

    let refusal_openai = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "status": "completed",
            "output": [{
                "type": "message",
                "content": [{"type": "refusal", "refusal": "policy declined"}]
            }],
            "usage": {"input_tokens": 10, "output_tokens": 4}
        }))
        .expect("json"),
    };
    let parsed_ref = super::openai_responses::parse_response(&refusal_openai).expect("refusal ok");
    assert_eq!(parsed_ref.stop_reason, DirectApiStopReason::Refusal);
    assert_eq!(parsed_ref.stop_reason_detail.as_deref(), Some("refusal"));
    assert_eq!(parsed_ref.text, "policy declined");

    let filtered_openai = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "status": "incomplete",
            "incomplete_details": {"reason": "content_filter"},
            "output": [{
                "type": "message",
                "content": [{"type": "output_text", "text": "half"}]
            }],
            "usage": {"input_tokens": 10, "output_tokens": 4}
        }))
        .expect("json"),
    };
    let parsed_filtered =
        super::openai_responses::parse_response(&filtered_openai).expect("filtered settles");
    assert_eq!(parsed_filtered.stop_reason, DirectApiStopReason::Safety);
    assert_eq!(
        parsed_filtered.stop_reason_detail.as_deref(),
        Some("content_filter")
    );

    let thought_google = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{
                "finishReason": "STOP",
                "content": {
                    "role": "model",
                    "parts": [
                        {"text": "hidden chain of thought", "thought": true},
                        {"text": "visible answer"}
                    ]
                }
            }],
            "usageMetadata": {"promptTokenCount": 5, "candidatesTokenCount": 3}
        }))
        .expect("json"),
    };
    let parsed_thought =
        super::google_generate_content::parse_response(&thought_google).expect("thought ok");
    assert_eq!(parsed_thought.text, "visible answer");
    assert!(parsed_thought.provider_payload.is_some());

    let safety_google = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{"finishReason": "SAFETY"}],
            "usageMetadata": {"promptTokenCount": 8, "totalTokenCount": 8}
        }))
        .expect("json"),
    };
    let parsed_safety =
        super::google_generate_content::parse_response(&safety_google).expect("safety settles");
    assert_eq!(parsed_safety.stop_reason, DirectApiStopReason::Safety);
    assert_eq!(parsed_safety.usage.output_tokens, 0);

    let blocked_google = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "promptFeedback": {"blockReason": "SAFETY"},
            "usageMetadata": {"promptTokenCount": 6}
        }))
        .expect("json"),
    };
    let parsed_blocked =
        super::google_generate_content::parse_response(&blocked_google).expect("blocked settles");
    assert_eq!(parsed_blocked.stop_reason, DirectApiStopReason::Safety);
    assert_eq!(parsed_blocked.stop_reason_detail.as_deref(), Some("SAFETY"));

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
    let zero_in = DirectApiTokenRates {
        input_micro_usd_per_m: 0,
        ..test_rates()
    };
    assert!(compute_max_reservation_micro_usd(10, Some(100), 100, &zero_in).is_err());
    assert!(compute_max_reservation_micro_usd(10, Some(100), 0, &test_rates()).is_err());
    assert!(compute_max_reservation_micro_usd(10, Some(5), 100, &test_rates()).is_err());
    assert_eq!(
        compute_max_reservation_micro_usd(10, Some(1_000), 1_000, &test_rates()).expect("ceiling"),
        4_200
    );
}

#[tokio::test]
async fn direct_api_vault_provider_concurrent_race_cancel_and_midflight_estop() {
    let fixture = Fixture::new("vault-race", DirectApiRuntime::AnthropicMessages, 20_000);
    let keystore: Arc<dyn MasterKeyStore> = Arc::new(InMemoryKeyStore::new());
    let key_provider = VaultDirectApiKeyProvider {
        db: Arc::clone(&fixture.db),
        data_dir: fixture.data_dir.clone(),
        keystore: Arc::clone(&keystore),
    };
    assert_eq!(
        key_provider
            .load_verified_key(&fixture.account_id)
            .await
            .expect_err("missing key file")
            .code(),
        "account_unavailable"
    );
    let file = KeychainOnlyFile::new(&fixture.data_dir, Arc::clone(&keystore));
    file.put(
        &format!("provider.{}.apiKey", fixture.account_id),
        SENTINEL_ANTHROPIC,
        "wrong-reg",
    )
    .expect("put wrong reg");
    assert_eq!(
        key_provider
            .load_verified_key(&fixture.account_id)
            .await
            .expect_err("mismatch reg")
            .code(),
        "binding_changed"
    );
    file.put(
        &format!("provider.{}.apiKey", fixture.account_id),
        SENTINEL_ANTHROPIC,
        "reg-1",
    )
    .expect("put matching reg");
    let loaded = key_provider
        .load_verified_key(&fixture.account_id)
        .await
        .expect("matching reg ok");
    assert_eq!(format!("{loaded}"), "[REDACTED]");

    let stub = StubServer::start(vec![
        StubAction::Json {
            status: 200,
            body: happy_response(DirectApiRuntime::AnthropicMessages),
        },
        StubAction::Json {
            status: 200,
            body: happy_response(DirectApiRuntime::AnthropicMessages),
        },
        StubAction::Hang(Duration::from_secs(2)),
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
    let executor = Arc::new(fixture.executor(transport.clone(), Arc::new(key_provider)));
    let ctx = fixture.context("t-race", 0);
    let req = fixture.request(200);
    let (r1, r2) = tokio::join!(
        executor.execute(&ctx, &req, None),
        executor.execute(&ctx, &req, None)
    );
    let executed_count = [&r1, &r2]
        .iter()
        .filter(|r| matches!(r, Ok(DirectApiCallOutcome::Executed { .. })))
        .count();
    let replayed_count = [&r1, &r2]
        .iter()
        .filter(|r| matches!(r, Ok(DirectApiCallOutcome::Replayed(_))))
        .count();
    assert_eq!(executed_count, 1);
    assert_eq!(replayed_count, 1);
    assert_eq!(stub.hits(), 1);

    let (drop_tx, mut drop_rx) = watch::channel(false);
    drop(drop_tx);
    let drop_res = executor
        .execute(&fixture.context("t-drop", 0), &req, Some(&mut drop_rx))
        .await
        .expect("dropped sender must not cancel");
    assert!(matches!(drop_res, DirectApiCallOutcome::Executed { .. }));
    assert_eq!(stub.hits(), 2);

    let (_pre_tx, mut pre_rx) = watch::channel(true);
    let pre_err = executor
        .execute(&fixture.context("t-pre-cancel", 0), &req, Some(&mut pre_rx))
        .await
        .expect_err("pre-cancel denied");
    assert_eq!(pre_err.code(), "direct_api_cancelled");
    assert_eq!(stub.hits(), 2);

    let (fly_tx, mut fly_rx) = watch::channel(false);
    let cancel_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(60)).await;
        let _ = fly_tx.send(true);
    });
    let fly_err = executor
        .execute(&fixture.context("t-fly-cancel", 0), &req, Some(&mut fly_rx))
        .await
        .expect_err("in-flight cancel");
    let _ = cancel_task.await;
    assert_eq!(fly_err.code(), "direct_api_cancelled");
    let fly_rec = fixture
        .db
        .direct_api_call(&DirectApiCallId {
            bot_id: fixture.bot_id.clone(),
            turn_id: "t-fly-cancel".to_string(),
            call_index: 0,
        })
        .expect("lookup")
        .expect("exists");
    assert_eq!(fly_rec.status, DirectApiCallStatus::UnknownOutcome);

    let entered = Arc::new(Notify::new());
    let proceed = Arc::new(Notify::new());
    let hook_keys = Arc::new(HookKeys {
        key: SENTINEL_ANTHROPIC.to_string(),
        entered: Arc::clone(&entered),
        proceed: Arc::clone(&proceed),
    });
    let hook_exec = Arc::new(fixture.executor(transport, hook_keys));
    let hook_exec_run = Arc::clone(&hook_exec);
    let hook_ctx = fixture.context("t-midflight-estop", 0);
    let hook_req = fixture.request(200);
    let handle =
        tokio::spawn(async move { hook_exec_run.execute(&hook_ctx, &hook_req, None).await });
    entered.notified().await;
    fixture
        .db
        .set_estop_with_expired_approvals(true)
        .expect("raise estop");
    proceed.notify_one();
    let mid_err = handle
        .await
        .expect("join")
        .expect_err("final recheck must block");
    assert_eq!(mid_err.code(), "estop_active");
    let mid_rec = fixture
        .db
        .direct_api_call(&DirectApiCallId {
            bot_id: fixture.bot_id.clone(),
            turn_id: "t-midflight-estop".to_string(),
            call_index: 0,
        })
        .expect("lookup")
        .expect("exists");
    assert_eq!(mid_rec.status, DirectApiCallStatus::Released);
    assert_eq!(
        mid_rec.release_reason,
        Some(DirectApiReleaseReason::NeverAttempted)
    );
    assert_eq!(stub.hits(), 3);
}

#[tokio::test]
async fn direct_api_call0_order_account_unavailable_and_google_max_tokens_bounds() {
    let fixture = Fixture::new("r3-order", DirectApiRuntime::GoogleGenerateContent, 10_000);
    let stub = StubServer::start(vec![]).await;
    let transport = Arc::new(
        LoopbackDirectApiTransport::for_loopback(
            stub.addr,
            Duration::from_secs(2),
            Duration::from_secs(2),
        )
        .expect("loopback"),
    );
    let keys = Arc::new(StaticKeys::new(&fixture.account_id, SENTINEL_GOOGLE));
    let executor = fixture.executor(transport, keys);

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
    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'estopped' WHERE bot_id = ?1",
                [&fixture.bot_id],
            )?;
            Ok(())
        })
        .expect("estop bot");
    let err = executor
        .execute(
            &fixture.context("t-bot-estop", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("per-bot estop must precede model allowlist");
    assert_eq!(err.code(), "estop_active");
    assert_eq!(err.http_status(), 403);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active', binding_id = NULL WHERE bot_id = ?1",
                [&fixture.bot_id],
            )?;
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) \
                 VALUES (?1, ?2, 1) \
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                af_desk_db::rusqlite::params![
                    format!("bot_provider_pref:{}", fixture.bot_id),
                    json!({
                        "harness": fixture.runtime.as_str(),
                        "model": fixture.model,
                        "accountId": fixture.account_id,
                    })
                    .to_string(),
                ],
            )?;
            Ok(())
        })
        .expect("clear binding with direct pref");
    let err = executor
        .execute(
            &fixture.context("t-sel-conflict", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("binding_selection_conflict must precede model allowlist");
    assert_eq!(err.code(), "binding_selection_conflict");
    assert_eq!(err.http_status(), 409);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "DELETE FROM desk_flags WHERE key = ?1",
                [format!("bot_provider_pref:{}", fixture.bot_id)],
            )?;
            conn.execute(
                "UPDATE bots SET binding_id = 'bind-direct-1' WHERE bot_id = ?1",
                [&fixture.bot_id],
            )?;
            conn.execute(
                "UPDATE provider_account_key_generations SET registration_id = NULL WHERE account_id = ?1",
                [&fixture.account_id],
            )?;
            Ok(())
        })
        .expect("restore binding and revoke key");
    write_settings(
        &fixture.data_dir,
        &base_settings(fixture.runtime, &fixture.model, &fixture.account_id),
    );
    let err = executor
        .execute(
            &fixture.context("t-revoked-acct", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("revoked key with valid allowlist must return account_unavailable");
    assert_eq!(err.code(), "account_unavailable");
    assert_eq!(err.http_status(), 409);

    fixture
        .db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE provider_account_key_generations SET registration_id = 'reg-1' WHERE account_id = ?1",
                [&fixture.account_id],
            )?;
            conn.execute(
                "UPDATE provider_accounts SET enabled = 0 WHERE id = ?1",
                [&fixture.account_id],
            )?;
            Ok(())
        })
        .expect("disable account");
    let err = executor
        .execute(
            &fixture.context("t-disabled-acct", 0),
            &fixture.request(200),
            None,
        )
        .await
        .expect_err("disabled account must return account_unavailable");
    assert_eq!(err.code(), "account_unavailable");
    assert_eq!(err.http_status(), 409);
    assert_eq!(stub.hits(), 0);

    let max_tokens_missing = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{
                "finishReason": "MAX_TOKENS",
                "content": {"role": "model", "parts": [{"text": "partial truncated answer"}]}
            }],
            "usageMetadata": {"promptTokenCount": 12}
        }))
        .expect("json"),
    };
    assert!(
        super::google_generate_content::parse_response(&max_tokens_missing).is_err(),
        "MAX_TOKENS with text and missing output usage must fail into UNKNOWN_OUTCOME"
    );

    let invalid_total = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{"finishReason": "SAFETY"}],
            "usageMetadata": {"promptTokenCount": 8, "totalTokenCount": "not-an-int"}
        }))
        .expect("json"),
    };
    assert!(super::google_generate_content::parse_response(&invalid_total).is_err());

    let contentless_malformed = DirectApiHttpResponse {
        status: 200,
        body: serde_json::to_vec(&json!({
            "candidates": [{"finishReason": "MALFORMED_FUNCTION_CALL"}],
            "usageMetadata": {"promptTokenCount": 9, "candidatesTokenCount": 0}
        }))
        .expect("json"),
    };
    let parsed = super::google_generate_content::parse_response(&contentless_malformed)
        .expect("explicit candidatesTokenCount settles");
    assert_eq!(parsed.usage.input_tokens, 9);
    assert_eq!(parsed.usage.output_tokens, 0);
}

#[test]
fn backup_restore_sanitization_disables_direct_api_budgets() {
    let dir = temp_dir("restore-budget");
    let db_path = dir.join("agentflow.db");
    let db =
        DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-restore-budget",
        "slug": "bot-restore-budget",
        "displayName": "Restore Budget Bot"
    }))
    .expect("create bot");
    db.set_direct_api_budget("bot-restore-budget", 500_000, true, 0)
        .expect("set budget");
    assert!(
        db.direct_api_budget("bot-restore-budget")
            .expect("budget")
            .active
    );
    db.close().expect("close db");
    drop(db);

    let epochs = std::collections::BTreeMap::new();
    let _report = crate::host_adopt::sanitize_and_verify_restored_desk_db(
        &db_path,
        &epochs,
        false,
        0,
        1_700_000_000_000,
    )
    .expect("sanitize restored db");

    let reopened = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("reopen db");
    let after = reopened
        .direct_api_budget("bot-restore-budget")
        .expect("budget after restore");
    assert!(
        !after.active,
        "restored direct API budgets must be inactive"
    );
    assert_eq!(after.cap_micro_usd, 500_000);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn direct_api_production_approval_constants_are_all_false() {
    assert_eq!(
        [
            super::activation::ANTHROPIC_MESSAGES_APPROVED,
            super::activation::OPENAI_RESPONSES_APPROVED,
            super::activation::GOOGLE_GENERATE_CONTENT_APPROVED,
        ],
        [false; 3]
    );
    let fresh = super::DirectApiRuntimeState::default().probe_snapshot(None, None, None);
    assert_eq!(
        [
            fresh.anthropic_approved,
            fresh.openai_approved,
            fresh.google_approved,
        ],
        [false; 3]
    );
}

#[test]
fn default_verified_drops_unsourced_and_tiered_models_and_covers_upper_bounds() {
    use super::pricing::DirectApiPricingCatalog as _;

    let catalog = StaticDirectApiPricingCatalog::default_verified();
    assert!(
        catalog
            .lookup_rates(DirectApiRuntime::AnthropicMessages, "claude-sonnet-4-5")
            .is_none(),
        "retired claude-sonnet-4-5 must be excluded"
    );
    assert!(
        !catalog.has_verified_rates(DirectApiRuntime::AnthropicMessages),
        "anthropic catalog must stay empty and fail closed until an active priced model is proven"
    );
    assert!(
        catalog
            .lookup_rates(DirectApiRuntime::GoogleGenerateContent, "gemini-2.5-pro")
            .is_none(),
        "gemini-2.5-pro has tiered >200k pricing with no repo source and must be excluded"
    );
    assert!(
        catalog
            .lookup_rates(DirectApiRuntime::OpenaiResponses, "gpt-4.1")
            .is_none(),
        "gpt-4.1 has no pricing source in the repo and must be excluded"
    );

    let gpt5 = catalog
        .lookup_rates(DirectApiRuntime::OpenaiResponses, "gpt-5")
        .expect("gpt-5 rates");
    assert!(gpt5.reasoning_micro_usd_per_m >= gpt5.output_micro_usd_per_m);
    assert!(gpt5.cache_write_micro_usd_per_m >= gpt5.input_micro_usd_per_m);

    let gpt5_mini = catalog
        .lookup_rates(DirectApiRuntime::OpenaiResponses, "gpt-5-mini")
        .expect("gpt-5-mini rates");
    assert_eq!(gpt5_mini.cache_read_micro_usd_per_m, 25_000);
    assert!(gpt5_mini.reasoning_micro_usd_per_m >= gpt5_mini.output_micro_usd_per_m);

    let flash = catalog
        .lookup_rates(DirectApiRuntime::GoogleGenerateContent, "gemini-2.5-flash")
        .expect("gemini-2.5-flash rates");
    assert!(flash.reasoning_micro_usd_per_m >= flash.output_micro_usd_per_m);
    assert!(flash.cache_write_micro_usd_per_m >= flash.input_micro_usd_per_m);
}

#[test]
fn lookup_verified_rates_rejects_missing_blank_and_invalid_rates() {
    let catalog = StaticDirectApiPricingCatalog::default_verified();
    for (runtime, model) in [
        (DirectApiRuntime::AnthropicMessages, "claude-sonnet-4-5"),
        (DirectApiRuntime::GoogleGenerateContent, "gemini-2.5-pro"),
        (DirectApiRuntime::OpenaiResponses, "gpt-4.1"),
        (DirectApiRuntime::AnthropicMessages, "claude-haiku-4-5"),
        (DirectApiRuntime::AnthropicMessages, "   "),
    ] {
        let err = super::pricing::lookup_verified_rates(&catalog, runtime, model)
            .expect_err("unpriced model must fail");
        assert_eq!(err.code(), af_desk_db::DIRECT_API_PRICING_UNAVAILABLE);
        assert_eq!(err.http_status(), 503);
    }
    let ok = super::pricing::lookup_verified_rates(
        &catalog,
        DirectApiRuntime::OpenaiResponses,
        " gpt-5 ",
    )
    .expect("trimmed cataloged model must succeed");
    assert_eq!(ok.output_micro_usd_per_m, 10_000_000);

    let invalid_catalog: StaticDirectApiPricingCatalog = [(
        DirectApiRuntime::OpenaiResponses,
        "bad-rate-model".to_string(),
        DirectApiTokenRates {
            rate_revision: 0,
            input_micro_usd_per_m: 1_000_000,
            cache_read_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m: 0,
            output_micro_usd_per_m: 1_000_000,
            reasoning_micro_usd_per_m: 1_000_000,
        },
    )]
    .into_iter()
    .collect();
    let err = super::pricing::lookup_verified_rates(
        &invalid_catalog,
        DirectApiRuntime::OpenaiResponses,
        "bad-rate-model",
    )
    .expect_err("invalid rates must fail");
    assert_eq!(err.code(), af_desk_db::DIRECT_API_PRICING_UNAVAILABLE);
    assert_eq!(err.http_status(), 503);
}

#[tokio::test]
async fn direct_api_service_tier_is_pinned_and_other_tier_keeps_unknown_outcome() {
    for (runtime, requested, standard) in [
        (
            DirectApiRuntime::AnthropicMessages,
            "standard_only",
            "standard",
        ),
        (DirectApiRuntime::OpenaiResponses, "default", "default"),
    ] {
        let answer = |tier: Value| {
            let mut body = happy_response(runtime);
            match runtime {
                DirectApiRuntime::AnthropicMessages => body["usage"]["service_tier"] = tier,
                _ => body["service_tier"] = tier,
            }
            StubAction::Json { status: 200, body }
        };
        let fixture = Fixture::new(&format!("tier-{}", runtime.as_str()), runtime, 50_000);
        let stub = StubServer::start(vec![
            answer(json!(standard)),
            answer(json!("priority")),
            answer(json!(7)),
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
        let outcome = executor
            .execute(
                &fixture.context("t-standard", 0),
                &fixture.request(200),
                None,
            )
            .await
            .expect("standard tier settles");
        assert!(matches!(outcome, DirectApiCallOutcome::Executed { .. }));
        for turn in ["t-priority", "t-not-a-string"] {
            let err = executor
                .execute(&fixture.context(turn, 0), &fixture.request(200), None)
                .await
                .expect_err("another tier has no verified rate");
            assert_eq!(
                err.code(),
                "direct_api_invalid_response",
                "{runtime:?} {turn}"
            );
            let rec = fixture
                .db
                .direct_api_call(&DirectApiCallId {
                    bot_id: fixture.bot_id.clone(),
                    turn_id: turn.to_string(),
                    call_index: 0,
                })
                .expect("call lookup")
                .expect("record exists");
            assert_eq!(
                rec.status,
                DirectApiCallStatus::UnknownOutcome,
                "{runtime:?} {turn}"
            );
        }
        for sent in stub.recorded() {
            assert_eq!(sent.body["service_tier"], requested, "{runtime:?}");
        }
        let budget = fixture
            .db
            .direct_api_budget(&fixture.bot_id)
            .expect("budget");
        assert_eq!(budget.settled_micro_usd, expected_happy_charge(runtime));
        assert_eq!(budget.reserved_micro_usd, 0);
        assert!(budget.unknown_micro_usd > 0);
    }
}
