#![forbid(unsafe_code)]

pub mod activation;
pub mod anthropic_messages;
pub mod executor;
pub mod google_generate_content;
pub mod openai_responses;
pub mod policy;
pub mod pricing;
pub mod sse_mcp;
#[cfg(test)]
mod tests;

#[cfg(any(test, feature = "test-support"))]
pub mod test_helpers {
    use std::collections::HashMap;
    use std::net::SocketAddr;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use af_desk_db::direct_api_binding::{direct_api_fixed_host, direct_api_vault_ref};
    use af_desk_db::write_usage::UsageInitiatorKind;
    use af_desk_db::{DeskDb, DirectApiBindingStore, DirectApiCallLedger, DirectApiTokenRates};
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
        DirectApiKeyFuture, DirectApiKeyProvider,
    };
    use super::pricing::StaticDirectApiPricingCatalog;
    use super::types::{
        DirectApiCallContext, DirectApiError, DirectApiMessage, DirectApiRequest, DirectApiRuntime,
        DirectApiSecret, DirectApiToolDef,
    };

    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    pub const SENTINEL_ANTHROPIC: &str = "sk-ant-test-sentinel-abc123";
    pub const SENTINEL_OPENAI: &str = "sk-proj-test-sentinel-def456";
    pub const SENTINEL_GOOGLE: &str = "AIzaTestSentinelXYZ789";
    pub const SENTINEL_PROMPT: &str = "TOP_SECRET_PROMPT_SENTINEL_999";

    pub fn temp_dir(label: &str) -> PathBuf {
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

    pub fn test_rates() -> DirectApiTokenRates {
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

    pub struct OpenGate;

    impl DirectApiCapabilityGate for OpenGate {
        fn is_runtime_available(&self, _runtime: DirectApiRuntime) -> bool {
            true
        }
    }

    pub struct StaticKeys {
        keys: Mutex<HashMap<String, Option<String>>>,
    }

    impl StaticKeys {
        pub fn new(account_id: &str, key: &str) -> Self {
            let mut map = HashMap::new();
            map.insert(account_id.to_string(), Some(key.to_string()));
            Self {
                keys: Mutex::new(map),
            }
        }

        pub fn clear(&self, account_id: &str) {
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

    #[derive(Clone)]
    pub struct RecordedRequest {
        pub uri: String,
        pub headers: Vec<(String, String)>,
        pub body: Value,
    }

    pub enum StubAction {
        Json { status: u16, body: Value },
        RawBytes { status: u16, body: Vec<u8> },
        Redirect(String),
        Hang(Duration),
    }

    pub struct StubServer {
        pub addr: SocketAddr,
        requests: Arc<Mutex<Vec<RecordedRequest>>>,
        count: Arc<AtomicUsize>,
        task: tokio::task::JoinHandle<()>,
    }

    impl StubServer {
        pub async fn start(mut script: Vec<StubAction>) -> Self {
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

        pub fn hits(&self) -> usize {
            self.count.load(Ordering::SeqCst)
        }

        pub fn recorded(&self) -> Vec<RecordedRequest> {
            self.requests.lock().expect("req lock").clone()
        }
    }

    impl Drop for StubServer {
        fn drop(&mut self) {
            self.task.abort();
        }
    }

    pub fn write_settings(data_dir: &Path, settings: &Value) {
        let encoded = serde_json::to_vec_pretty(settings).expect("encode settings");
        std::fs::write(data_dir.join("settings.json"), encoded).expect("write settings");
    }

    pub fn base_settings(runtime: DirectApiRuntime, model: &str, account_id: &str) -> Value {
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

    pub struct Fixture {
        pub root: PathBuf,
        pub data_dir: PathBuf,
        pub db: Arc<DeskDb>,
        pub bot_id: String,
        pub account_id: String,
        pub model: String,
        pub runtime: DirectApiRuntime,
    }

    impl Fixture {
        pub fn new_with_migrations(
            label: &str,
            runtime: DirectApiRuntime,
            cap_micro_usd: i64,
            migrations: &Path,
        ) -> Self {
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
            let db = DeskDb::open(&db_path, Some(migrations)).expect("open db");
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

        pub fn context(&self, turn_id: &str, call_index: u32) -> DirectApiCallContext {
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

        pub fn request(&self, max_output_tokens: u32) -> DirectApiRequest {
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

        pub fn executor(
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

        pub fn db_contains_secret(&self, needle: &str) -> bool {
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
}
pub mod transport;
pub mod turn;
pub mod types;

pub(crate) fn required_non_negative_i64(
    obj: &serde_json::Map<String, serde_json::Value>,
    key: &str,
) -> Result<i64, DirectApiError> {
    let raw = obj
        .get(key)
        .and_then(serde_json::Value::as_i64)
        .ok_or_else(|| DirectApiError::invalid_response(format!("Missing usage field '{key}'")))?;
    if raw < 0 {
        return Err(DirectApiError::invalid_response(format!(
            "Usage field '{key}' must be non-negative"
        )));
    }
    Ok(raw)
}

pub use activation::DirectApiRuntimeState;

pub use executor::{
    DirectApiCallExecutor, DirectApiCapabilityGate, DirectApiExecutor, DirectApiExecutorConfig,
    DirectApiKeyProvider, ProductionCapabilityGate, VaultDirectApiKeyProvider,
};
pub use pricing::{DirectApiPricingCatalog, StaticDirectApiPricingCatalog};
pub use transport::{
    DirectApiAuthHeader, DirectApiHttpRequest, DirectApiHttpResponse, DirectApiTransport,
    DirectApiTransportBuilder, DirectApiTransportError, DirectApiTransportFuture,
    ReqwestDirectApiTransport, ValidatedDirectApiTarget,
};
#[cfg(any(test, feature = "test-support"))]
pub use transport::{LoopbackDirectApiTransport, LoopbackTransportBuilder};
pub use types::{
    DirectApiCallContext, DirectApiCallOutcome, DirectApiError, DirectApiErrorDetails,
    DirectApiMessage, DirectApiRequest, DirectApiResponse, DirectApiRuntime, DirectApiSecret,
    DirectApiStopReason, DirectApiToolCall, DirectApiToolDef, DirectApiToolResult,
    DirectApiTurnPin,
};
