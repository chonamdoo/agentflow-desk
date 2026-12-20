#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::personal_connections::actions::{
    ClaimPersonalActionInput, PersonalActionActor, PersonalActionActorKind,
};
use af_desk_db::personal_connections::{ReadContext, ReadPrincipal};
use af_desk_db::write::now_millis;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, PersistenceMode, ServerVault};
use http_body_util::{BodyExt, Full};
use hyper::body::Bytes;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::oneshot;

const TOKEN: &str = "pa13-personal-action-approval-token-0123456789";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-pa13-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir temp root");
    dir
}

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations")
}

struct TestHarness {
    server: RunningServer,
    root: PathBuf,
    data_dir: PathBuf,
    vault: Arc<ServerVault>,
}

impl TestHarness {
    async fn start(label: &str) -> Self {
        let root = temp_root(label);
        let vault = Arc::new(ServerVault::with_backends(
            Some(root.join("data")),
            Arc::new(InMemoryKeyStore::new()),
            Arc::new(MapEnvLookup::empty()),
        ));
        Self::start_with_root(root, vault).await
    }

    async fn start_with_root(root: PathBuf, vault: Arc<ServerVault>) -> Self {
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("lock home");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&discovery_home).expect("discovery home");
        fs::create_dir_all(&discovery_bin).expect("discovery bin");

        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.7.14-pa13".to_string(),
            instance_id: "pa13-inst".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn test server");
        let _ = vault.load_persisted();
        server.replace_test_vault(Arc::clone(&vault));
        Self {
            server,
            root,
            data_dir,
            vault,
        }
    }

    fn port(&self) -> u16 {
        self.server.local_addr.port()
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    async fn stop_keep_disk(self) -> (PathBuf, Arc<ServerVault>) {
        let root = self.root;
        let vault = self.vault;
        self.server.shutdown().await;
        (root, vault)
    }

    async fn shutdown(self) {
        let root = self.root;
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(root);
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("http1 handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(Method::from_bytes(method.as_bytes()).expect("valid method"))
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let bytes = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            Bytes::from(v.to_string().into_bytes())
        }
        None => Bytes::new(),
    };
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let body_bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&body_bytes).unwrap_or(Value::Null);
    (status, val)
}

async fn owner_req(
    port: u16,
    method: &str,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    send_http(port, method, path, Some(TOKEN), body).await
}

async fn pair_mobile_device(port: u16, scope: &str, device_id: &str) -> String {
    let (st, pair_code) = owner_req(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": scope })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{pair_code}");
    let (st, auth) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code["code"],
            "env": pair_code["environmentId"],
            "deviceId": device_id,
            "deviceName": device_id,
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{auth}");
    auth["sessionToken"]
        .as_str()
        .or_else(|| auth["accessToken"].as_str())
        .or_else(|| auth["token"].as_str())
        .expect("paired mobile token")
        .to_string()
}

#[derive(Clone, Copy)]
enum ProviderWriteMode {
    Normal,
    DropAfterWrite,
    DropWithoutWrite,
    StallAfterWrite,
}

struct MutableSyntheticProvider {
    addr: SocketAddr,
    mode: Arc<Mutex<ProviderWriteMode>>,
    write_count: Arc<AtomicUsize>,
    lookup_count: Arc<AtomicUsize>,
    stall_signal: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl MutableSyntheticProvider {
    async fn start(initial_mode: ProviderWriteMode) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind synthetic provider");
        let addr = listener.local_addr().expect("provider addr");
        let mode = Arc::new(Mutex::new(initial_mode));
        let write_count = Arc::new(AtomicUsize::new(0));
        let lookup_count = Arc::new(AtomicUsize::new(0));
        let effects: Arc<Mutex<HashMap<String, String>>> = Arc::new(Mutex::new(HashMap::new()));
        let stall_signal: Arc<Mutex<Option<oneshot::Sender<()>>>> = Arc::new(Mutex::new(None));

        let m_bg = Arc::clone(&mode);
        let w_bg = Arc::clone(&write_count);
        let l_bg = Arc::clone(&lookup_count);
        let e_bg = Arc::clone(&effects);
        let s_bg = Arc::clone(&stall_signal);
        let (tx, mut rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accept = listener.accept() => {
                        let Ok((stream, _)) = accept else { break; };
                        let m = Arc::clone(&m_bg);
                        let w = Arc::clone(&w_bg);
                        let l = Arc::clone(&l_bg);
                        let e = Arc::clone(&e_bg);
                        let s = Arc::clone(&s_bg);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                                let m = Arc::clone(&m);
                                let w = Arc::clone(&w);
                                let l = Arc::clone(&l);
                                let e = Arc::clone(&e);
                                let s = Arc::clone(&s);
                                async move {
                                    let method = req.method().clone();
                                    let path = req.uri().path().to_string();
                                    let effect_hdr = req
                                        .headers()
                                        .get("x-agentflow-effect-id")
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("")
                                        .to_string();
                                    let _bytes = req
                                        .into_body()
                                        .collect()
                                        .await
                                        .map(|c| c.to_bytes())
                                        .unwrap_or_default();

                                    if method == Method::GET {
                                        l.fetch_add(1, Ordering::SeqCst);
                                        let found = e
                                            .lock()
                                            .expect("lock effects")
                                            .get(&effect_hdr)
                                            .cloned();
                                        let body = if path.contains("/gmail/v1/users/me/messages") {
                                            if let Some(id) = found {
                                                json!({ "messages": [{ "id": id }] })
                                            } else {
                                                json!({ "messages": [], "resultSizeEstimate": 0 })
                                            }
                                        } else if path.contains("/conversations.history") {
                                            if let Some(ts) = found {
                                                json!({
                                                    "ok": true,
                                                    "has_more": false,
                                                    "messages": [{
                                                        "ts": ts,
                                                        "metadata": {
                                                            "event_type": "af_personal_action",
                                                            "event_payload": { "effect_id": effect_hdr }
                                                        }
                                                    }]
                                                })
                                            } else {
                                                json!({ "ok": true, "has_more": false, "messages": [] })
                                            }
                                        } else if path.contains("/calendar/v3/calendars/") {
                                            if let Some(id) = found {
                                                json!({
                                                    "items": [{
                                                        "id": id,
                                                        "extendedProperties": {
                                                            "private": { "afEffectId": effect_hdr }
                                                        }
                                                    }]
                                                })
                                            } else {
                                                json!({ "items": [] })
                                            }
                                        } else {
                                            json!({})
                                        };
                                        return Ok::<_, hyper::Error>(
                                            Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(body.to_string())))
                                                .expect("lookup resp"),
                                        );
                                    }

                                    let cur_mode = *m.lock().expect("lock mode");
                                    match cur_mode {
                                        ProviderWriteMode::DropWithoutWrite => Ok(Response::builder()
                                            .status(StatusCode::SERVICE_UNAVAILABLE)
                                            .body(Full::new(Bytes::from("upstream drop")))
                                            .expect("drop resp")),
                                        ProviderWriteMode::DropAfterWrite => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("msg-lost-{n}");
                                            e.lock().expect("lock effects").insert(effect_hdr, ext_id);
                                            Ok(Response::builder()
                                                .status(StatusCode::BAD_GATEWAY)
                                                .body(Full::new(Bytes::from("response lost")))
                                                .expect("lost resp"))
                                        }
                                        ProviderWriteMode::StallAfterWrite => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("evt-crash-{n}");
                                            e.lock().expect("lock effects").insert(effect_hdr, ext_id);
                                            if let Some(sig) = s.lock().expect("lock sig").take() {
                                                let _ = sig.send(());
                                            }
                                            tokio::time::sleep(std::time::Duration::from_secs(30)).await;
                                            Ok(Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(r#"{"id":"late"}"#)))
                                                .expect("late resp"))
                                        }
                                        ProviderWriteMode::Normal => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("ext-ok-{n}");
                                            e.lock()
                                                .expect("lock effects")
                                                .insert(effect_hdr, ext_id.clone());
                                            let body = if path.contains("/chat.postMessage") {
                                                json!({ "ok": true, "ts": ext_id })
                                            } else {
                                                json!({ "id": ext_id })
                                            };
                                            Ok(Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(body.to_string())))
                                                .expect("ok resp"))
                                        }
                                    }
                                }
                            });
                            let _ = hyper::server::conn::http1::Builder::new()
                                .serve_connection(io, svc)
                                .await;
                        });
                    }
                }
            }
        });

        Self {
            addr,
            mode,
            write_count,
            lookup_count,
            stall_signal,
            shutdown_tx: Some(tx),
        }
    }

    fn set_mode(&self, next: ProviderWriteMode) {
        *self.mode.lock().expect("lock mode") = next;
    }

    fn arm_stall_signal(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        *self.stall_signal.lock().expect("lock sig") = Some(tx);
        rx
    }

    fn write_count(&self) -> usize {
        self.write_count.load(Ordering::SeqCst)
    }

    fn lookup_count(&self) -> usize {
        self.lookup_count.load(Ordering::SeqCst)
    }
}

impl Drop for MutableSyntheticProvider {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

struct SeededScope {
    owner: String,
    bot_id: String,
    conversation_id: String,
    slack_conn_id: String,
    gmail_conn_id: String,
    gcal_conn_id: String,
}

async fn seed_personal_scope(h: &TestHarness, provider_addr: SocketAddr) -> SeededScope {
    h.server
        .set_connector_egress_override("slack-pa13.test:80", provider_addr);
    h.server
        .set_connector_egress_override("gmail-pa13.test:80", provider_addr);
    h.server
        .set_connector_egress_override("connector.test.example:80", provider_addr);

    let db = h.db();
    let (owner, binding) = db
        .personal_install_owner(true)
        .expect("provision owner")
        .expect("owner tuple");

    let (st, bot_resp) = owner_req(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "slug": "pa13-bot",
            "displayName": "PA13 Action Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");
    let bot_id = bot_resp["bot"]["botId"]
        .as_str()
        .or_else(|| bot_resp["botId"].as_str())
        .expect("botId")
        .to_string();

    let conv_id = format!("conv-pa13-{bot_id}");
    let now = now_millis();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
             VALUES (?1, ?2, 'Private PA13', ?3, ?3)",
            af_desk_db::rusqlite::params![&conv_id, &bot_id, now],
        )?;
        Ok(())
    })
    .expect("create private conversation");

    db.upsert_connector_with_vault_meta(
        &json!({
            "id": "slack-pa13",
            "kind": "slack",
            "label": "Slack PA13",
            "transportMode": "webhook",
            "state": "connected",
            "config": { "apiBaseUrl": "http://slack-pa13.test/api" }
        }),
        Some("vault:connector.slack-pa13"),
        None,
        None,
    )
    .expect("seed slack connector");
    h.vault
        .set_secret(
            "connector.slack-pa13",
            &json!({ "botToken": "synthetic-slack-token-pa13" }).to_string(),
            PersistenceMode::MemoryOnly,
        )
        .expect("slack secret");
    let slack_conn_id = db
        .link_verified_personal_account(&owner, "slack-pa13", "slack-acct-1")
        .expect("link slack personal account");

    db.upsert_connector_with_vault_meta(
        &json!({
            "id": "gmail-pa13",
            "kind": "gmail",
            "label": "Gmail PA13",
            "transportMode": "oauth_rest",
            "state": "connected",
            "config": { "apiBaseUrl": "http://gmail-pa13.test" }
        }),
        Some("vault:connector.gmail-pa13"),
        None,
        None,
    )
    .expect("seed gmail connector");
    h.vault
        .set_secret(
            "connector.gmail-pa13",
            &json!({ "accessToken": "synthetic-gmail-token-pa13" }).to_string(),
            PersistenceMode::MemoryOnly,
        )
        .expect("gmail secret");
    let gmail_conn_id = db
        .link_verified_personal_account(&owner, "gmail-pa13", "gmail-acct-1")
        .expect("link gmail personal account");

    let gcal_conn_id = format!("pconn-gcal-{}", SEQ.fetch_add(1, Ordering::Relaxed));
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO personal_oauth_sources (connector, kind, owner, binding, instance) \
             VALUES ('gcal-pa13', 'google_calendar', ?1, ?2, 'inst-gcal-pa13')",
            af_desk_db::rusqlite::params![&owner, &binding],
        )?;
        conn.execute(
            "INSERT INTO personal_connections (id, owner, binding, connector, account, version, status) \
             VALUES (?1, ?2, ?3, 'gcal-pa13', 'gcal-acct-1', 1, 'active')",
            af_desk_db::rusqlite::params![&gcal_conn_id, &owner, &binding],
        )?;
        Ok(())
    })
    .expect("seed google calendar personal oauth connection");
    h.vault
        .set_secret(
            &format!("personal.{gcal_conn_id}"),
            &json!({ "accessToken": "synthetic-gcal-token-pa13" }).to_string(),
            PersistenceMode::MemoryOnly,
        )
        .expect("gcal secret");

    SeededScope {
        owner,
        bot_id,
        conversation_id: conv_id,
        slack_conn_id,
        gmail_conn_id,
        gcal_conn_id,
    }
}

async fn grant_action(
    port: u16,
    conn_id: &str,
    bot_id: &str,
    conv_id: &str,
    action_kind: &str,
    allow: bool,
) -> (StatusCode, Value) {
    owner_req(
        port,
        "PUT",
        "/api/personal-connections/action-permission",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": action_kind,
            "allow": allow
        })),
    )
    .await
}

async fn propose_and_request_approval(
    port: u16,
    conn_id: &str,
    bot_id: &str,
    conv_id: &str,
    action_kind: &str,
    device_scope: &str,
    payload: Value,
) -> Value {
    let (st, prop) = owner_req(
        port,
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": action_kind,
            "deviceScope": device_scope,
            "payload": payload
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop}");
    assert_eq!(prop["action"]["state"], "proposed");
    let action_id = prop["action"]["actionId"].as_str().unwrap();

    let (st, req_appr) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req_appr}");
    assert_eq!(req_appr["action"]["state"], "pending_approval");
    req_appr["action"].clone()
}

fn bound_body(action: &Value) -> Value {
    json!({
        "approvalId": action["approvalId"],
        "canonicalPayloadSha256": action["canonicalPayloadSha256"],
        "permissionVersion": action["permissionVersion"],
        "effectId": action["effectId"],
    })
}

#[tokio::test]
async fn capability_gate_canonical_paths_registered_actions_and_hidden_fields_blocked() {
    let h = TestHarness::start("cap-gate").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let (st, snap) = owner_req(h.port(), "GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.action"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.action"]["reason"],
        "disabled"
    );

    let (st, cap_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{cap_err}");
    assert_eq!(cap_err["error"]["capability"], "personal_assist.action");

    let db = h.db();
    db.set_personal_read_permission(
        &scope.gmail_conn_id,
        &ReadPrincipal {
            owner: scope.owner.clone(),
            device: "local".into(),
            bot: scope.bot_id.clone(),
            context: ReadContext::Direct(scope.conversation_id.clone()),
        },
        "mail.list",
        true,
    )
    .expect("grant mail.list read permission");
    let (st, still_disabled) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{still_disabled}");
    assert_eq!(
        still_disabled["error"]["capability"],
        "personal_assist.action"
    );

    for bad_path in [
        "/api/personal-connections/actions/",
        "/api/personal-connections/act%69ons",
        "/api/personal-connections/actions/propose/",
        "/api/personal-connections/actions/bad%20id/approve",
        "/api/personal-connections/actions/a/b/c",
    ] {
        let (st, _) = owner_req(h.port(), "POST", bad_path, Some(json!({}))).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "path={bad_path}");
    }

    for invalid_kind in [
        "browser.click",
        "web.click",
        "web.submit",
        "shell.exec",
        "mail.list",
    ] {
        let (st, err) = grant_action(
            h.port(),
            &scope.slack_conn_id,
            &scope.bot_id,
            &scope.conversation_id,
            invalid_kind,
            true,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::UNPROCESSABLE_ENTITY,
            "{invalid_kind}: {err}"
        );
        assert_eq!(err["error"]["code"], "invalid_action_kind");
    }

    let (st, granted) = grant_action(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{granted}");

    let (st, snap_after) = owner_req(h.port(), "GET", "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap_after["capabilities"]["items"]["personal_assist.action"]["state"],
        "available"
    );

    let (st, browser_click_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.slack_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "browser.click",
            "deviceScope": "owner_devices",
            "payload": { "selector": "#confirm" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{browser_click_err}");
    assert_eq!(browser_click_err["error"]["code"], "invalid_action_kind");

    let (st, hidden_field_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.slack_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "channel.send",
            "deviceScope": "owner_devices",
            "payload": {
                "channelId": "C_OPS",
                "text": "Visible preview text",
                "hiddenFieldOutsidePreview": "secret-extra"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{hidden_field_err}");
    assert_eq!(hidden_field_err["error"]["code"], "invalid_action_payload");
    assert_eq!(provider.write_count(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn concurrent_two_device_approval_and_duplicate_execute_trigger_at_most_once() {
    let h = TestHarness::start("concurrent").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    for (conn_id, kind) in [
        (&scope.slack_conn_id, "channel.send"),
        (&scope.gmail_conn_id, "mail.send"),
        (&scope.gcal_conn_id, "calendar.create"),
    ] {
        let (st, g) = grant_action(
            h.port(),
            conn_id,
            &scope.bot_id,
            &scope.conversation_id,
            kind,
            true,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{kind}: {g}");
    }

    let dev_a_tok = pair_mobile_device(h.port(), "mobile:standard", "dev-std-a").await;
    let dev_b_tok = pair_mobile_device(h.port(), "mobile:standard", "dev-std-b").await;

    let action = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "owner_devices",
        json!({
            "channelId": "C_PA13",
            "text": "Concurrent approval check"
        }),
    )
    .await;
    let action_id = action["actionId"].as_str().unwrap().to_string();
    let approve_path = format!("/api/personal-connections/actions/{action_id}/approve");
    let exec_path = format!("/api/personal-connections/actions/{action_id}/execute");
    let proof = bound_body(&action);

    let (res_a, res_b) = tokio::join!(
        send_http(
            h.port(),
            "POST",
            &approve_path,
            Some(&dev_a_tok),
            Some(proof.clone())
        ),
        send_http(
            h.port(),
            "POST",
            &approve_path,
            Some(&dev_b_tok),
            Some(proof.clone())
        ),
    );
    let approve_ok_count = [res_a.0, res_b.0]
        .iter()
        .filter(|&&st| st == StatusCode::OK)
        .count();
    let approve_conflict_count = [res_a.0, res_b.0]
        .iter()
        .filter(|&&st| st == StatusCode::CONFLICT)
        .count();
    assert_eq!(
        approve_ok_count, 1,
        "expected exactly 1 approval winner: a={res_a:?}, b={res_b:?}"
    );
    assert_eq!(approve_conflict_count, 1);

    let (exec_1, exec_2, exec_3) = tokio::join!(
        send_http(
            h.port(),
            "POST",
            &exec_path,
            Some(&dev_a_tok),
            Some(proof.clone())
        ),
        send_http(
            h.port(),
            "POST",
            &exec_path,
            Some(&dev_b_tok),
            Some(proof.clone())
        ),
        owner_req(h.port(), "POST", &exec_path, Some(proof.clone())),
    );
    let exec_ok_count = [exec_1.0, exec_2.0, exec_3.0]
        .iter()
        .filter(|&&st| st == StatusCode::OK)
        .count();
    assert_eq!(
        exec_ok_count, 1,
        "expected at most 1 execution winner: e1={exec_1:?} e2={exec_2:?} e3={exec_3:?}"
    );
    assert_eq!(
        provider.write_count(),
        1,
        "concurrent approval + duplicate execution must trigger external side effect at most 1 time"
    );

    let (st_replay, replay_body) = owner_req(h.port(), "POST", &exec_path, Some(proof)).await;
    assert_eq!(st_replay, StatusCode::CONFLICT, "{replay_body}");
    assert_eq!(provider.write_count(), 1);

    let cal_action = propose_and_request_approval(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "local_only",
        json!({
            "calendarId": "primary",
            "title": "Design Sync",
            "start": "2026-12-21T10:00:00+09:00",
            "end": "2026-12-21T11:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "attendees": ["teammate@example.test"],
            "sendInvites": false
        }),
    )
    .await;
    let cal_id = cal_action["actionId"].as_str().unwrap();
    let cal_proof = bound_body(&cal_action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cal_id}/approve"),
        Some(cal_proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, cal_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cal_id}/execute"),
        Some(cal_proof),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cal_exec}");
    assert_eq!(cal_exec["state"], "succeeded");
    assert_eq!(provider.write_count(), 2);

    h.shutdown().await;
}

#[tokio::test]
async fn zero_execution_gates_readonly_expired_tampered_edited_revoked_rejected_and_estop() {
    let h = TestHarness::start("zero-gates").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    for (conn_id, kind) in [
        (&scope.slack_conn_id, "channel.send"),
        (&scope.gmail_conn_id, "mail.send"),
    ] {
        let (st, g) = grant_action(
            h.port(),
            conn_id,
            &scope.bot_id,
            &scope.conversation_id,
            kind,
            true,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{g}");
    }

    let ro_tok = pair_mobile_device(h.port(), "mobile:readonly", "dev-ro-1").await;
    let std_tok = pair_mobile_device(h.port(), "mobile:standard", "dev-std-1").await;

    let action_ro = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "owner_devices",
        json!({ "channelId": "C_RO", "text": "Readonly must fail" }),
    )
    .await;
    let aid_ro = action_ro["actionId"].as_str().unwrap();
    let proof_ro = bound_body(&action_ro);

    for (method, path, body) in [
        (
            "GET",
            format!("/api/personal-connections/actions/{aid_ro}"),
            None,
        ),
        (
            "POST",
            format!("/api/personal-connections/actions/{aid_ro}/approve"),
            Some(proof_ro.clone()),
        ),
        (
            "POST",
            format!("/api/personal-connections/actions/{aid_ro}/reject"),
            Some(json!({})),
        ),
        (
            "POST",
            format!("/api/personal-connections/actions/{aid_ro}/execute"),
            Some(proof_ro.clone()),
        ),
    ] {
        let (st, body_resp) = send_http(h.port(), method, &path, Some(&ro_tok), body).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {body_resp}");
    }

    let action_local = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "local_only",
        json!({ "channelId": "C_LOCAL", "text": "Local only scope" }),
    )
    .await;
    let aid_local = action_local["actionId"].as_str().unwrap();
    let (st, resp) = send_http(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_local}/approve"),
        Some(&std_tok),
        Some(bound_body(&action_local)),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{resp}");
    assert_eq!(resp["error"]["code"], "device_scope_denied");

    let mut tampered_sha = proof_ro.clone();
    tampered_sha["canonicalPayloadSha256"] = json!("0".repeat(64));
    let (st, resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_ro}/approve"),
        Some(tampered_sha),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "payload_hash_mismatch");

    let mut tampered_eff = proof_ro.clone();
    tampered_eff["effectId"] = json!("pa_eff_tampered");
    let (st, resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_ro}/approve"),
        Some(tampered_eff),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{resp}");
    assert_eq!(resp["error"]["code"], "approval_binding_mismatch");

    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_ro}/approve"),
        Some(proof_ro.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, edited) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/actions/{aid_ro}"),
        Some(json!({
            "payload": { "channelId": "C_OTHER_TARGET", "text": "Edited target invalidates approval" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{edited}");
    assert_eq!(edited["action"]["state"], "proposed");
    assert!(edited["action"]["approvalId"].is_null());

    let (st, old_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_ro}/execute"),
        Some(proof_ro),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{old_exec}");
    assert_eq!(old_exec["error"]["code"], "approval_not_approved");

    let action_rej = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "owner_devices",
        json!({ "channelId": "C_REJ", "text": "Will reject" }),
    )
    .await;
    let aid_rej = action_rej["actionId"].as_str().unwrap();
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_rej}/reject"),
        Some(json!({ "reason": "user_cancelled" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, rej_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_rej}/execute"),
        Some(bound_body(&action_rej)),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rej_exec}");
    assert_eq!(rej_exec["error"]["code"], "action_rejected");

    let action_exp = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "owner_devices",
        json!({ "channelId": "C_EXP", "text": "Will expire" }),
    )
    .await;
    let aid_exp = action_exp["actionId"].as_str().unwrap();
    let proof_exp = bound_body(&action_exp);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_exp}/approve"),
        Some(proof_exp.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let db = h.db();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE personal_action_approvals SET expires_at = ?2 WHERE action_id = ?1",
            af_desk_db::rusqlite::params![aid_exp, now_millis() - 5_000],
        )?;
        Ok(())
    })
    .expect("expire action");
    let (st, exp_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_exp}/execute"),
        Some(proof_exp),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{exp_exec}");
    assert_eq!(exp_exec["error"]["code"], "approval_expired");

    let action_rev = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "owner_devices",
        json!({ "channelId": "C_REV", "text": "Will revoke permission" }),
    )
    .await;
    let aid_rev = action_rev["actionId"].as_str().unwrap();
    let proof_rev = bound_body(&action_rev);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_rev}/approve"),
        Some(proof_rev.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = grant_action(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, rev_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_rev}/execute"),
        Some(proof_rev),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rev_exec}");
    assert_eq!(rev_exec["error"]["code"], "permission_revoked");

    let (st, _) = grant_action(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let action_reval = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "local_only",
        json!({ "channelId": "C_REVAL", "text": "Revoke between claim and dispatch" }),
    )
    .await;
    let aid_reval = action_reval["actionId"].as_str().unwrap().to_string();
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_reval}/approve"),
        Some(bound_body(&action_reval)),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let current_boot: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT boot FROM personal_workflow_server WHERE singleton = 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("read boot id");
    let local_actor = PersonalActionActor {
        kind: PersonalActionActorKind::LocalOwner,
        actor: "desktop_owner:local-human".to_string(),
        device_id: "desktop_owner:local-human".to_string(),
    };
    let claimed = db
        .claim_personal_action_lease(ClaimPersonalActionInput {
            owner: scope.owner.clone(),
            actor: local_actor.clone(),
            boot_id: current_boot.clone(),
            action_id: aid_reval.clone(),
            approval_id: action_reval["approvalId"].as_str().unwrap().to_string(),
            canonical_payload_sha256: action_reval["canonicalPayloadSha256"]
                .as_str()
                .unwrap()
                .to_string(),
            permission_version: action_reval["permissionVersion"].as_i64().unwrap(),
            effect_id: action_reval["effectId"].as_str().unwrap().to_string(),
        })
        .expect("claim lease before mid-flight revoke");
    let (st, _) = grant_action(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        false,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let reval_err = db
        .revalidate_and_mark_dispatch_attempted(
            &scope.owner,
            &local_actor,
            &current_boot,
            &claimed.action_id,
            &claimed.lease_id,
        )
        .expect_err("revalidation after revoke must fail before dispatch");
    assert!(
        format!("{reval_err:?}").contains("permission_revoked"),
        "unexpected reval err: {reval_err:?}"
    );
    let (st, reval_view) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid_reval}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(reval_view["action"]["state"], "failed_confirmed");

    let action_estop = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "owner_devices",
        json!({
            "to": ["recipient@example.test"],
            "subject": "Estop test",
            "body": "Must never send under estop"
        }),
    )
    .await;
    let aid_estop = action_estop["actionId"].as_str().unwrap();
    let proof_estop = bound_body(&action_estop);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_estop}/approve"),
        Some(proof_estop.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    db.set_estop_with_expired_approvals(true)
        .expect("enable estop");
    let (st, estop_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_estop}/execute"),
        Some(proof_estop.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{estop_exec}");
    assert_eq!(estop_exec["error"]["code"], "estop_active");

    db.set_estop_with_expired_approvals(false)
        .expect("disable estop");
    let (st, post_estop_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_estop}/execute"),
        Some(proof_estop),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{post_estop_exec}");

    assert_eq!(
        provider.write_count(),
        0,
        "all negative gates must trigger 0 external side effects"
    );

    h.shutdown().await;
}

#[tokio::test]
async fn response_loss_after_external_success_zero_retries_reconnect_dedup_and_reconcile() {
    let h = TestHarness::start("response-loss").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::DropAfterWrite).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let (st, _) = grant_action(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let mail_payload = json!({
        "to": ["alice@example.test"],
        "subject": "Quarterly Update",
        "body": "Attached summary for Q4."
    });
    let action = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "owner_devices",
        mail_payload.clone(),
    )
    .await;
    let action_id = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_body(&action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, exec_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/execute"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{exec_resp}");
    assert_eq!(exec_resp["state"], "outcome_uncertain");
    assert_eq!(exec_resp["reconcileRequired"], true);
    assert_eq!(provider.write_count(), 1);

    let (st_dup, dup_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/execute"),
        Some(proof),
    )
    .await;
    assert_eq!(st_dup, StatusCode::CONFLICT, "{dup_resp}");
    assert_eq!(
        dup_resp["error"]["code"],
        "outcome_uncertain_reconcile_required"
    );
    assert_eq!(provider.write_count(), 1);

    let (st, _) = owner_req(
        h.port(),
        "DELETE",
        &format!("/api/personal-connections/revoke/{}", scope.gmail_conn_id),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let db = h.db();
    let reconnected_conn_id = db
        .link_verified_personal_account(&scope.owner, "gmail-pa13", "gmail-acct-1")
        .expect("reconnect same provider account");
    assert_ne!(reconnected_conn_id, scope.gmail_conn_id);
    let (st, _) = grant_action(
        h.port(),
        &reconnected_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st_reprop, reprop_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": reconnected_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "deviceScope": "owner_devices",
            "payload": mail_payload.clone()
        })),
    )
    .await;
    assert_eq!(st_reprop, StatusCode::CONFLICT, "{reprop_err}");
    assert_eq!(reprop_err["error"]["code"], "effect_reconcile_required");
    assert_eq!(provider.write_count(), 1);

    let (st_rec, rec_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK, "{rec_resp}");
    assert_eq!(rec_resp["state"], "succeeded");
    assert_eq!(rec_resp["externalRef"], "msg-lost-1");
    assert_eq!(provider.write_count(), 1);
    assert!(provider.lookup_count() >= 1);

    provider.set_mode(ProviderWriteMode::DropWithoutWrite);
    let absent_payload = json!({
        "to": ["bob@example.test"],
        "subject": "Confirmed Absent Retry",
        "body": "Provider dropped before applying."
    });
    let action2 = propose_and_request_approval(
        h.port(),
        &reconnected_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "local_only",
        absent_payload.clone(),
    )
    .await;
    let aid2 = action2["actionId"].as_str().unwrap().to_string();
    let proof2 = bound_body(&action2);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/approve"),
        Some(proof2.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exec2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/execute"),
        Some(proof2),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{exec2}");
    assert_eq!(exec2["state"], "outcome_uncertain");
    assert_eq!(provider.write_count(), 1);

    let (st, rec2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rec2}");
    assert_eq!(rec2["state"], "failed_confirmed");
    assert_eq!(provider.write_count(), 1);

    provider.set_mode(ProviderWriteMode::Normal);
    let action3 = propose_and_request_approval(
        h.port(),
        &reconnected_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "local_only",
        absent_payload,
    )
    .await;
    let aid3 = action3["actionId"].as_str().unwrap();
    let proof3 = bound_body(&action3);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/approve"),
        Some(proof3.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exec3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/execute"),
        Some(proof3),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exec3}");
    assert_eq!(exec3["state"], "succeeded");
    assert_eq!(provider.write_count(), 2);

    h.shutdown().await;
}

#[tokio::test]
async fn server_crash_right_after_external_success_zero_reexec_before_reconcile() {
    let h1 = TestHarness::start("crash-restart").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::StallAfterWrite).await;
    let scope = seed_personal_scope(&h1, provider.addr).await;

    let (st, _) = grant_action(
        h1.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let cal_payload = json!({
        "calendarId": "primary",
        "title": "Crash Recovery Event",
        "start": "2026-12-22T14:00:00+09:00",
        "end": "2026-12-22T15:00:00+09:00",
        "timeZone": "Asia/Seoul",
        "attendees": ["partner@example.test"],
        "sendInvites": true
    });
    let action = propose_and_request_approval(
        h1.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "owner_devices",
        cal_payload.clone(),
    )
    .await;
    let action_id = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_body(&action);
    let (st, _) = owner_req(
        h1.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let written_rx = provider.arm_stall_signal();
    let port1 = h1.port();
    let exec_path = format!("/api/personal-connections/actions/{action_id}/execute");
    let proof_bg = proof.clone();
    let bg_exec = tokio::spawn(async move {
        let _ = send_http(port1, "POST", &exec_path, Some(TOKEN), Some(proof_bg)).await;
    });

    tokio::time::timeout(std::time::Duration::from_secs(10), written_rx)
        .await
        .expect("provider received external write before crash")
        .expect("signal sender alive");
    assert_eq!(provider.write_count(), 1);

    let (root, vault) = h1.stop_keep_disk().await;
    bg_exec.abort();

    provider.set_mode(ProviderWriteMode::Normal);
    let h2 = TestHarness::start_with_root(root.clone(), vault).await;
    h2.server
        .set_connector_egress_override("connector.test.example:80", provider.addr);

    let (st, after_restart) = owner_req(
        h2.port(),
        "GET",
        &format!("/api/personal-connections/actions/{action_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_restart}");
    assert_eq!(after_restart["action"]["state"], "outcome_uncertain");
    assert_eq!(
        after_restart["action"]["outcomeCode"],
        "server_restarted_after_dispatch"
    );

    let (st_reexec, reexec_err) = owner_req(
        h2.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/execute"),
        Some(proof),
    )
    .await;
    assert_eq!(st_reexec, StatusCode::CONFLICT, "{reexec_err}");
    assert_eq!(
        reexec_err["error"]["code"],
        "outcome_uncertain_reconcile_required"
    );
    assert_eq!(
        provider.write_count(),
        1,
        "0 re-executions allowed after restart before reconciliation"
    );

    let (st_reprop, reprop_err) = owner_req(
        h2.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.gcal_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "calendar.create",
            "deviceScope": "owner_devices",
            "payload": cal_payload
        })),
    )
    .await;
    assert_eq!(st_reprop, StatusCode::CONFLICT, "{reprop_err}");
    assert_eq!(reprop_err["error"]["code"], "effect_reconcile_required");
    assert_eq!(provider.write_count(), 1);

    let (st_rec, rec_resp) = owner_req(
        h2.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK, "{rec_resp}");
    assert_eq!(rec_resp["state"], "succeeded");
    assert_eq!(rec_resp["externalRef"], "evt-crash-1");
    assert_eq!(provider.write_count(), 1);

    h2.shutdown().await;
}

#[tokio::test]
async fn audit_record_captures_actor_timestamp_target_ref_outcome_with_zero_raw_content() {
    let h = TestHarness::start("audit-redaction").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let (st, _) = grant_action(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let secret_rcpt = "secret-recipient-991@example.test";
    let secret_subject = "SYNTHETIC_SUBJECT_MARKER_882";
    let secret_body = "SYNTHETIC_BODY_MARKER_991 private personal message";

    let action = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "owner_devices",
        json!({
            "to": [secret_rcpt],
            "subject": secret_subject,
            "body": secret_body
        }),
    )
    .await;
    let action_id = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_body(&action);

    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exec_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/execute"),
        Some(proof),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{exec_resp}");
    assert_eq!(exec_resp["state"], "succeeded");

    let (st, audit_resp) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{action_id}/audit"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{audit_resp}");
    let audit_rows = audit_resp["audit"].as_array().expect("audit array");
    let kinds: Vec<&str> = audit_rows
        .iter()
        .filter_map(|r| r["eventKind"].as_str())
        .collect();
    for expected in [
        "proposed",
        "approval_requested",
        "approved",
        "claimed",
        "dispatch_attempted",
        "succeeded",
    ] {
        assert!(
            kinds.contains(&expected),
            "missing audit event {expected} in {kinds:?}"
        );
    }
    let succeeded_row = audit_rows
        .iter()
        .find(|r| r["eventKind"] == "succeeded")
        .expect("succeeded audit row");
    assert_eq!(succeeded_row["actor"], "desktop_owner:local-human");
    assert!(succeeded_row["recordedAt"].as_i64().unwrap_or(0) > 0);
    assert!(
        succeeded_row["targetRef"]
            .as_str()
            .unwrap_or("")
            .starts_with("gmail:rcpt:")
    );
    assert_eq!(succeeded_row["outcome"], "succeeded");
    assert_eq!(succeeded_row["externalRef"], "ext-ok-1");

    let (st, action_after) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{action_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(action_after["action"]["preview"].is_null());

    let serialized_api = format!("{audit_resp}{action_after}{exec_resp}");
    for marker in [secret_rcpt, secret_subject, secret_body] {
        assert!(
            !serialized_api.contains(marker),
            "raw marker leaked into API response: {marker}"
        );
    }

    let db = h.db();
    let db_dump = db
        .with_conn(|conn| {
            let mut blob = String::new();
            let mut s1 = conn.prepare(
                "SELECT audit_id, action_id, effect_id, event_kind, actor, device_id, \
                        action_kind, connection_id, target_ref, outcome, outcome_code, \
                        COALESCE(external_ref, '') \
                 FROM personal_action_audit",
            )?;
            let r1 = s1.query_map([], |r| {
                Ok(format!(
                    "{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                    r.get::<_, String>(5)?,
                    r.get::<_, String>(6)?,
                    r.get::<_, String>(7)?,
                    r.get::<_, String>(8)?,
                    r.get::<_, String>(9)?,
                    r.get::<_, String>(10)?,
                    r.get::<_, String>(11)?,
                ))
            })?;
            for row in r1 {
                blob.push_str(&row?);
            }
            let mut s2 = conn.prepare(
                "SELECT COALESCE(payload_json, ''), target_ref, COALESCE(outcome_code, '') \
                 FROM personal_action_approvals WHERE action_id = ?1",
            )?;
            let r2 = s2.query_map([&action_id], |r| {
                Ok(format!(
                    "{}|{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                ))
            })?;
            for row in r2 {
                blob.push_str(&row?);
            }
            let mut s3 = conn
                .prepare("SELECT type, payload FROM events WHERE type LIKE 'personal_action.%'")?;
            let r3 = s3.query_map([], |r| {
                Ok(format!(
                    "{}|{}",
                    r.get::<_, String>(0)?,
                    r.get::<_, String>(1)?
                ))
            })?;
            for row in r3 {
                blob.push_str(&row?);
            }
            Ok(blob)
        })
        .expect("dump audit and events");
    for marker in [secret_rcpt, secret_subject, secret_body] {
        assert!(
            !db_dump.contains(marker),
            "raw marker leaked into DB audit/events/terminal action: {marker}"
        );
    }

    let _unused_path_check: &Path = &h.data_dir;
    h.shutdown().await;
}
