#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::personal_connections::actions::{
    ClaimPersonalActionInput, PersonalActionActor, PersonalActionActorKind,
};
use af_desk_db::personal_connections::{ReadContext, ReadPrincipal};
use af_desk_db::write::now_millis;
use af_desk_db::{DeskDb, KNOWN_PROVIDER_IDS};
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

#[path = "support/fake_push.rs"]
mod fake_push;
use fake_push::{Pushes, start_fake_push};

const TOKEN: &str = "pa13-personal-action-approval-token-0123456789";
const UNSEEN_PROVIDER: &str = "unseen-provider";
const PHONE_PATHS: [&str; 2] = ["/3/device/apns-personal", "/fcm/send"];
const PRIVATE_WORDS: [&str; 3] = [
    "private.person@example.com",
    "Private subject line",
    "Private body text",
];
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
    let request = json!({ "allowLoopback": true, "scope": scope });
    pair_phone(port, request, device_id).await
}

async fn pair_phone(port: u16, request: Value, device_id: &str) -> String {
    let (st, pair_code) = owner_req(port, "POST", "/api/network/mobile-pair", Some(request)).await;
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

#[derive(Default)]
struct SyntheticProviderRecords {
    gmail_messages: Vec<(String, String)>,
    slack_messages: Vec<(String, Option<String>, String, String)>,
    calendar_events: Vec<(String, String, String)>,
}

struct MutableSyntheticProvider {
    addr: SocketAddr,
    mode: Arc<Mutex<ProviderWriteMode>>,
    write_count: Arc<AtomicUsize>,
    lookup_count: Arc<AtomicUsize>,
    records: Arc<Mutex<SyntheticProviderRecords>>,
    stall_signal: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    stall_release: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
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
        let records = Arc::new(Mutex::new(SyntheticProviderRecords::default()));
        let stall_signal: Arc<Mutex<Option<oneshot::Sender<()>>>> = Arc::new(Mutex::new(None));
        let stall_release: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(None));

        let m_bg = Arc::clone(&mode);
        let w_bg = Arc::clone(&write_count);
        let l_bg = Arc::clone(&lookup_count);
        let r_bg = Arc::clone(&records);
        let s_bg = Arc::clone(&stall_signal);
        let sr_bg = Arc::clone(&stall_release);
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
                        let r = Arc::clone(&r_bg);
                        let s = Arc::clone(&s_bg);
                        let sr = Arc::clone(&sr_bg);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                                let m = Arc::clone(&m);
                                let w = Arc::clone(&w);
                                let l = Arc::clone(&l);
                                let r = Arc::clone(&r);
                                let s = Arc::clone(&s);
                                let sr = Arc::clone(&sr);
                                async move {
                                    let method = req.method().clone();
                                    let path = req.uri().path().to_string();
                                    let query = req.uri().query().unwrap_or("").to_string();
                                    let query_map: HashMap<String, String> =
                                        url::form_urlencoded::parse(query.as_bytes())
                                            .into_owned()
                                            .collect();
                                    let post_effect_hdr = req
                                        .headers()
                                        .get("x-agentflow-effect-id")
                                        .and_then(|v| v.to_str().ok())
                                        .unwrap_or("")
                                        .to_string();
                                    let bytes = req
                                        .into_body()
                                        .collect()
                                        .await
                                        .map(|c| c.to_bytes())
                                        .unwrap_or_default();

                                    if method == Method::GET {
                                        l.fetch_add(1, Ordering::SeqCst);
                                        let guard = r.lock().expect("lock records");
                                        if let Some(msg_id) =
                                            path.strip_prefix("/gmail/v1/users/me/messages/")
                                        {
                                            if let Some((id, eid)) =
                                                guard.gmail_messages.iter().find(|(id, _)| id == msg_id)
                                            {
                                                let body = json!({
                                                    "id": id,
                                                    "payload": {
                                                        "headers": [
                                                            { "name": "X-AgentFlow-Effect-Id", "value": eid },
                                                            { "name": "Message-ID", "value": format!("<{eid}@agentflow.local>") }
                                                        ]
                                                    }
                                                });
                                                return Ok::<_, hyper::Error>(
                                                    Response::builder()
                                                        .status(StatusCode::OK)
                                                        .header("content-type", "application/json")
                                                        .body(Full::new(Bytes::from(body.to_string())))
                                                        .expect("gmail meta resp"),
                                                );
                                            }
                                            return Ok(Response::builder()
                                                .status(StatusCode::NOT_FOUND)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(r#"{"error":{"code":404}}"#)))
                                                .expect("gmail 404 resp"));
                                        }
                                        let body = if path == "/gmail/v1/users/me/messages" {
                                            let q = query_map.get("q").map(String::as_str).unwrap_or("");
                                            let matched: Vec<Value> = guard
                                                .gmail_messages
                                                .iter()
                                                .filter(|(_, eid)| {
                                                    q == format!("rfc822msgid:<{eid}@agentflow.local>")
                                                })
                                                .map(|(id, _)| json!({ "id": id }))
                                                .collect();
                                            json!({
                                                "messages": matched,
                                                "resultSizeEstimate": matched.len()
                                            })
                                        } else if path.ends_with("/conversations.history") {
                                            let ch = query_map
                                                .get("channel")
                                                .map(String::as_str)
                                                .unwrap_or("");
                                            let msgs: Vec<Value> = guard
                                                .slack_messages
                                                .iter()
                                                .filter(|(c, thread_ts, _, _)| {
                                                    c == ch && thread_ts.is_none()
                                                })
                                                .map(|(_, _, ts, eid)| {
                                                    json!({
                                                        "ts": ts,
                                                        "metadata": {
                                                            "event_type": "af_personal_action",
                                                            "event_payload": { "effect_id": eid }
                                                        }
                                                    })
                                                })
                                                .collect();
                                            json!({ "ok": true, "has_more": false, "messages": msgs })
                                        } else if path.ends_with("/conversations.replies") {
                                            let ch = query_map
                                                .get("channel")
                                                .map(String::as_str)
                                                .unwrap_or("");
                                            let parent_ts =
                                                query_map.get("ts").map(String::as_str).unwrap_or("");
                                            let msgs: Vec<Value> = guard
                                                .slack_messages
                                                .iter()
                                                .filter(|(c, thread_ts, _, _)| {
                                                    c == ch && thread_ts.as_deref() == Some(parent_ts)
                                                })
                                                .map(|(_, _, ts, eid)| {
                                                    json!({
                                                        "ts": ts,
                                                        "thread_ts": parent_ts,
                                                        "metadata": {
                                                            "event_type": "af_personal_action",
                                                            "event_payload": { "effect_id": eid }
                                                        }
                                                    })
                                                })
                                                .collect();
                                            json!({ "ok": true, "has_more": false, "messages": msgs })
                                        } else if let Some(rest) =
                                            path.strip_prefix("/calendar/v3/calendars/")
                                            && let Some(cal_id) = rest.strip_suffix("/events")
                                        {
                                            let prop = query_map
                                                .get("privateExtendedProperty")
                                                .map(String::as_str)
                                                .unwrap_or("");
                                            let wanted_eid = prop.strip_prefix("afEffectId=").unwrap_or("");
                                            let items: Vec<Value> = guard
                                                .calendar_events
                                                .iter()
                                                .filter(|(c, _, eid)| c == cal_id && eid == wanted_eid)
                                                .map(|(_, id, eid)| {
                                                    json!({
                                                        "id": id,
                                                        "extendedProperties": {
                                                            "private": { "afEffectId": eid }
                                                        }
                                                    })
                                                })
                                                .collect();
                                            json!({ "items": items })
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

                                    let parsed_req: Value =
                                        serde_json::from_slice(&bytes).unwrap_or(Value::Null);
                                    if path == "/calendar/v3/freeBusy" {
                                        let mut cals = serde_json::Map::new();
                                        if let Some(items) =
                                            parsed_req.get("items").and_then(Value::as_array)
                                        {
                                            for item in items {
                                                if let Some(cid) =
                                                    item.get("id").and_then(Value::as_str)
                                                {
                                                    cals.insert(
                                                        cid.to_string(),
                                                        json!({ "busy": [] }),
                                                    );
                                                }
                                            }
                                        }
                                        let fb_body = json!({
                                            "kind": "calendar#freeBusy",
                                            "timeMin": parsed_req["timeMin"],
                                            "timeMax": parsed_req["timeMax"],
                                            "calendars": cals
                                        });
                                        return Ok::<_, hyper::Error>(
                                            Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(fb_body.to_string())))
                                                .expect("freebusy resp"),
                                        );
                                    }
                                    let record_write = |ext_id: &str| {
                                        let mut guard = r.lock().expect("lock records");
                                        if path.contains("/gmail/v1/users/me/messages/send") {
                                            guard
                                                .gmail_messages
                                                .push((ext_id.to_string(), post_effect_hdr.clone()));
                                        } else if path.contains("/chat.postMessage") {
                                            let ch = parsed_req["channel"]
                                                .as_str()
                                                .unwrap_or("")
                                                .to_string();
                                            let thread_ts = parsed_req["thread_ts"]
                                                .as_str()
                                                .map(str::to_string);
                                            let eid = parsed_req
                                                .pointer("/metadata/event_payload/effect_id")
                                                .and_then(Value::as_str)
                                                .unwrap_or("")
                                                .to_string();
                                            guard.slack_messages.push((
                                                ch,
                                                thread_ts,
                                                ext_id.to_string(),
                                                eid,
                                            ));
                                        } else if let Some(rest) =
                                            path.strip_prefix("/calendar/v3/calendars/")
                                            && let Some(cal_id) = rest.strip_suffix("/events")
                                        {
                                            let eid = parsed_req
                                                .pointer("/extendedProperties/private/afEffectId")
                                                .and_then(Value::as_str)
                                                .unwrap_or("")
                                                .to_string();
                                            guard.calendar_events.push((
                                                cal_id.to_string(),
                                                ext_id.to_string(),
                                                eid,
                                            ));
                                        }
                                    };

                                    let cur_mode = *m.lock().expect("lock mode");
                                    match cur_mode {
                                        ProviderWriteMode::DropWithoutWrite => Ok(Response::builder()
                                            .status(StatusCode::SERVICE_UNAVAILABLE)
                                            .body(Full::new(Bytes::from("upstream drop")))
                                            .expect("drop resp")),
                                        ProviderWriteMode::DropAfterWrite => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("msg-lost-{n}");
                                            record_write(&ext_id);
                                            Ok(Response::builder()
                                                .status(StatusCode::BAD_GATEWAY)
                                                .body(Full::new(Bytes::from("response lost")))
                                                .expect("lost resp"))
                                        }
                                        ProviderWriteMode::StallAfterWrite => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("evt-crash-{n}");
                                            record_write(&ext_id);
                                            if let Some(sig) = s.lock().expect("lock sig").take() {
                                                let _ = sig.send(());
                                            }
                                            let rel_rx = sr.lock().expect("lock rel").take();
                                            if let Some(rel) = rel_rx {
                                                let _ = tokio::time::timeout(
                                                    std::time::Duration::from_secs(30),
                                                    rel,
                                                )
                                                .await;
                                            } else {
                                                tokio::time::sleep(
                                                    std::time::Duration::from_secs(30),
                                                )
                                                .await;
                                            }
                                            let body = json!({ "id": ext_id });
                                            Ok(Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(body.to_string())))
                                                .expect("late resp"))
                                        }
                                        ProviderWriteMode::Normal => {
                                            let n = w.fetch_add(1, Ordering::SeqCst) + 1;
                                            let ext_id = format!("ext-ok-{n}");
                                            record_write(&ext_id);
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
            records,
            stall_signal,
            stall_release,
            shutdown_tx: Some(tx),
        }
    }

    fn seed_unrelated_gmail(&self, id: &str, effect_id: &str) {
        self.records
            .lock()
            .expect("lock records")
            .gmail_messages
            .push((id.to_string(), effect_id.to_string()));
    }

    fn set_mode(&self, next: ProviderWriteMode) {
        *self.mode.lock().expect("lock mode") = next;
    }

    fn arm_stall_signal(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        *self.stall_signal.lock().expect("lock sig") = Some(tx);
        rx
    }

    fn arm_stall_release(&self) -> oneshot::Sender<()> {
        let (tx, rx) = oneshot::channel();
        *self.stall_release.lock().expect("lock rel") = Some(rx);
        tx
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
            &json!({
                "kind": "google_calendar",
                "subject": "gcal-acct-1",
                "client": "pa13-client",
                "secret": null,
                "access": "synthetic-gcal-token-pa13",
                "refresh": null,
                "expires": now_millis() + 3_600_000,
                "scopes": [
                    "openid",
                    "https://www.googleapis.com/auth/calendar.freebusy",
                    "https://www.googleapis.com/auth/calendar.events"
                ],
                "remember": false
            })
            .to_string(),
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
        .claim_personal_action_lease(
            ClaimPersonalActionInput {
                owner: scope.owner.clone(),
                actor: local_actor.clone(),
                boot_id: current_boot.clone(),
                lease_id: "pa_lease_test_reval".to_string(),
                action_id: aid_reval.clone(),
                approval_id: action_reval["approvalId"].as_str().unwrap().to_string(),
                canonical_payload_sha256: action_reval["canonicalPayloadSha256"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                permission_version: action_reval["permissionVersion"].as_i64().unwrap(),
                effect_id: action_reval["effectId"].as_str().unwrap().to_string(),
            },
            |_| false,
        )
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

    let (st, multi_rcpt_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.gmail_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "deviceScope": "local_only",
            "payload": {
                "to": ["one@example.test,two@example.test"],
                "subject": "Comma injection test",
                "body": "Must be rejected"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{multi_rcpt_err}");
    assert_eq!(multi_rcpt_err["error"]["code"], "invalid_action_payload");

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

    let estop_appr_id = action_estop["approvalId"].as_str().unwrap();
    let legacy_only_err = db
        .approve_bot_approval_only(&scope.bot_id, estop_appr_id, "desktop_owner:local-human")
        .expect_err("legacy approve_bot_approval_only must reject pa_appr_*");
    assert!(
        format!("{legacy_only_err:?}").contains("personal_action_approval_required"),
        "unexpected legacy_only_err: {legacy_only_err:?}"
    );

    let (st_tkt, issued_tkt) = owner_req(
        h.port(),
        "POST",
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": estop_appr_id,
            "action": "approve",
            "payloadSha256": action_estop["canonicalPayloadSha256"],
            "policyEpoch": action_estop["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_tkt, StatusCode::CREATED, "{issued_tkt}");
    let (st_disp, disp_err) = owner_req(
        h.port(),
        "POST",
        "/api/bots/tickets/dispatch",
        Some(json!({ "kind": "ticket", "ticket": issued_tkt["ticket"] })),
    )
    .await;
    assert_eq!(st_disp, StatusCode::FORBIDDEN, "{disp_err}");
    assert_eq!(
        disp_err["error"]["code"],
        "personal_action_approval_required"
    );

    let action_legacy_deny = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "owner_devices",
        json!({
            "to": ["deny-test@example.test"],
            "subject": "Legacy deny audit test",
            "body": "Must record operator_denied audit"
        }),
    )
    .await;
    let aid_legacy_deny = action_legacy_deny["actionId"].as_str().unwrap();
    let appr_legacy_deny = action_legacy_deny["approvalId"].as_str().unwrap();
    let (st_deny, deny_resp) = owner_req(
        h.port(),
        "POST",
        &format!(
            "/api/bots/{}/approvals/{appr_legacy_deny}/deny",
            scope.bot_id
        ),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK, "{deny_resp}");
    let legacy_deny_audit_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM personal_action_audit \
                 WHERE action_id = ?1 AND event_kind = 'rejected' AND outcome_code = 'operator_denied'",
                [aid_legacy_deny],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("check legacy deny audit");
    assert_eq!(legacy_deny_audit_count, 1);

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

    let estop_audit_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM personal_action_audit \
                 WHERE action_id = ?1 AND event_kind = 'revoked' AND outcome_code = 'estop_active'",
                [aid_estop],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("check estop audit");
    assert_eq!(estop_audit_count, 1);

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

    let action_conn_rev = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "owner_devices",
        json!({
            "to": ["conn-rev@example.test"],
            "subject": "Connection revoke audit test",
            "body": "Must record connection_revoked audit"
        }),
    )
    .await;
    let aid_conn_rev = action_conn_rev["actionId"].as_str().unwrap();
    let (st_crev, crev_resp) = owner_req(
        h.port(),
        "DELETE",
        &format!("/api/personal-connections/revoke/{}", scope.gmail_conn_id),
        None,
    )
    .await;
    assert_eq!(st_crev, StatusCode::OK, "{crev_resp}");
    let conn_rev_audit_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM personal_action_audit \
                 WHERE action_id = ?1 AND event_kind = 'revoked' AND outcome_code = 'connection_revoked'",
                [aid_conn_rev],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("check connection_revoked audit");
    assert_eq!(conn_rev_audit_count, 1);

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
            "payload": mail_payload.clone(),
            "confirmRepeat": true
        })),
    )
    .await;
    assert_eq!(st_reprop, StatusCode::CONFLICT, "{reprop_err}");
    assert_eq!(reprop_err["error"]["code"], "effect_reconcile_required");
    assert_eq!(provider.write_count(), 1);

    let (st_fake404, fake404_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/reconcile"),
        Some(json!({ "providerResultId": "fake-missing-id-404" })),
    )
    .await;
    assert_eq!(
        st_fake404,
        StatusCode::SERVICE_UNAVAILABLE,
        "{fake404_resp}"
    );
    assert_eq!(fake404_resp["state"], "outcome_uncertain");

    provider.seed_unrelated_gmail("msg-unrelated-999", "pa_eff_other_action");
    let (st_spoof, spoof_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/reconcile"),
        Some(json!({ "providerResultId": "msg-unrelated-999" })),
    )
    .await;
    assert_eq!(st_spoof, StatusCode::SERVICE_UNAVAILABLE, "{spoof_resp}");
    assert_eq!(spoof_resp["state"], "outcome_uncertain");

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
    assert!(provider.lookup_count() >= 3);

    let (st_default_dup, default_dup_err) = owner_req(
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
    assert_eq!(st_default_dup, StatusCode::CONFLICT, "{default_dup_err}");
    assert_eq!(default_dup_err["error"]["code"], "effect_already_succeeded");

    provider.set_mode(ProviderWriteMode::Normal);
    let (st_repeat, repeat_prop) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": reconnected_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "deviceScope": "owner_devices",
            "payload": mail_payload,
            "confirmRepeat": true
        })),
    )
    .await;
    assert_eq!(st_repeat, StatusCode::CREATED, "{repeat_prop}");
    let repeat_id = repeat_prop["action"]["actionId"].as_str().unwrap();
    let (st, repeat_req) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{repeat_id}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{repeat_req}");
    let repeat_proof = bound_body(&repeat_req["action"]);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{repeat_id}/approve"),
        Some(repeat_proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, repeat_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{repeat_id}/execute"),
        Some(repeat_proof),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{repeat_exec}");
    assert_eq!(repeat_exec["state"], "succeeded");
    assert_eq!(provider.write_count(), 2);

    provider.set_mode(ProviderWriteMode::DropWithoutWrite);
    let gmail_lag_payload = json!({
        "to": ["lag@example.test"],
        "subject": "Gmail Search Lag Must Stay Uncertain",
        "body": "Empty Gmail search cannot prove absence."
    });
    let action_lag = propose_and_request_approval(
        h.port(),
        &reconnected_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "local_only",
        gmail_lag_payload,
    )
    .await;
    let aid_lag = action_lag["actionId"].as_str().unwrap().to_string();
    let proof_lag = bound_body(&action_lag);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_lag}/approve"),
        Some(proof_lag.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, exec_lag) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_lag}/execute"),
        Some(proof_lag),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{exec_lag}");
    assert_eq!(exec_lag["state"], "outcome_uncertain");
    let (st, rec_lag) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_lag}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{rec_lag}");
    assert_eq!(rec_lag["state"], "outcome_uncertain");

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
    provider.set_mode(ProviderWriteMode::DropAfterWrite);
    let thread_action = propose_and_request_approval(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        "local_only",
        json!({
            "channelId": "C_THREAD",
            "threadTs": "1700000100.000200",
            "text": "Thread reply response loss test"
        }),
    )
    .await;
    let thread_aid = thread_action["actionId"].as_str().unwrap();
    let thread_proof = bound_body(&thread_action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{thread_aid}/approve"),
        Some(thread_proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, thread_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{thread_aid}/execute"),
        Some(thread_proof),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{thread_exec}");
    assert_eq!(thread_exec["state"], "outcome_uncertain");
    assert_eq!(provider.write_count(), 3);
    let (st, thread_rec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{thread_aid}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{thread_rec}");
    assert_eq!(thread_rec["state"], "succeeded");
    assert_eq!(provider.write_count(), 3);

    let (st, _) = grant_action(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    provider.set_mode(ProviderWriteMode::DropWithoutWrite);
    let absent_cal_payload = json!({
        "calendarId": "primary",
        "title": "Confirmed Absent Calendar Event",
        "start": "2026-12-23T09:00:00+09:00",
        "end": "2026-12-23T10:00:00+09:00",
        "timeZone": "Asia/Seoul",
        "sendInvites": false
    });
    let action2 = propose_and_request_approval(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "local_only",
        absent_cal_payload.clone(),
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
    assert_eq!(provider.write_count(), 3);

    let (st, rec2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rec2}");
    assert_eq!(rec2["state"], "failed_confirmed");
    assert_eq!(provider.write_count(), 3);

    provider.set_mode(ProviderWriteMode::Normal);
    let action3 = propose_and_request_approval(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "local_only",
        absent_cal_payload,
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
    assert_eq!(provider.write_count(), 4);

    h.shutdown().await;
}

#[tokio::test]
async fn in_boot_abandoned_claim_recovers_to_outcome_uncertain_without_restart() {
    let h = TestHarness::start("in-boot-recovery").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let (st, _) = grant_action(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let action = propose_and_request_approval(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "local_only",
        json!({
            "calendarId": "primary",
            "title": "Abandoned In-Boot Claim",
            "start": "2026-12-24T11:00:00+09:00",
            "end": "2026-12-24T12:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "sendInvites": false
        }),
    )
    .await;
    let aid = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_body(&action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let db = h.db();
    let boot: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT boot FROM personal_workflow_server WHERE singleton = 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("boot id");
    let local_actor = PersonalActionActor {
        kind: PersonalActionActorKind::LocalOwner,
        actor: "desktop_owner:local-human".to_string(),
        device_id: "desktop_owner:local-human".to_string(),
    };
    let claimed = db
        .claim_personal_action_lease(
            ClaimPersonalActionInput {
                owner: scope.owner.clone(),
                actor: local_actor.clone(),
                boot_id: boot.clone(),
                lease_id: "pa_lease_test_abandoned".to_string(),
                action_id: aid.clone(),
                approval_id: action["approvalId"].as_str().unwrap().to_string(),
                canonical_payload_sha256: action["canonicalPayloadSha256"]
                    .as_str()
                    .unwrap()
                    .to_string(),
                permission_version: action["permissionVersion"].as_i64().unwrap(),
                effect_id: action["effectId"].as_str().unwrap().to_string(),
            },
            |_| false,
        )
        .expect("claim in-boot lease");
    db.revalidate_and_mark_dispatch_attempted(
        &scope.owner,
        &local_actor,
        &boot,
        &claimed.action_id,
        &claimed.lease_id,
    )
    .expect("mark dispatch attempted");

    let (st, view) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{view}");
    assert_eq!(view["action"]["state"], "outcome_uncertain");
    assert_eq!(
        view["action"]["outcomeCode"],
        "claim_abandoned_after_dispatch"
    );

    let (st_exec, exec_err) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/execute"),
        Some(proof),
    )
    .await;
    assert_eq!(st_exec, StatusCode::CONFLICT, "{exec_err}");
    assert_eq!(
        exec_err["error"]["code"],
        "outcome_uncertain_reconcile_required"
    );

    let (st_rec, rec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_rec, StatusCode::OK, "{rec}");
    assert_eq!(rec["state"], "failed_confirmed");
    assert_eq!(provider.write_count(), 0);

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

#[tokio::test]
async fn live_in_flight_lease_is_never_recovered_by_concurrent_get_or_list() {
    let h = TestHarness::start("live-lease").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::StallAfterWrite).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let (st, _) = grant_action(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let action = propose_and_request_approval(
        h.port(),
        &scope.gcal_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "calendar.create",
        "local_only",
        json!({
            "calendarId": "primary",
            "title": "Live In-Flight Lease Guard",
            "start": "2026-12-25T10:00:00+09:00",
            "end": "2026-12-25T11:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "sendInvites": false
        }),
    )
    .await;
    let aid = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_body(&action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let written_rx = provider.arm_stall_signal();
    let release_tx = provider.arm_stall_release();
    let port = h.port();
    let exec_path = format!("/api/personal-connections/actions/{aid}/execute");
    let bg_exec =
        tokio::spawn(
            async move { send_http(port, "POST", &exec_path, Some(TOKEN), Some(proof)).await },
        );

    tokio::time::timeout(std::time::Duration::from_secs(10), written_rx)
        .await
        .expect("provider received live dispatch")
        .expect("stall signal alive");
    assert_eq!(provider.write_count(), 1);

    let (st_list, list_resp) =
        owner_req(h.port(), "GET", "/api/personal-connections/actions", None).await;
    assert_eq!(st_list, StatusCode::OK, "{list_resp}");
    let listed = list_resp["actions"]
        .as_array()
        .expect("actions array")
        .iter()
        .find(|a| a["actionId"] == aid)
        .expect("action in list");
    assert_eq!(listed["state"], "claimed");

    let (st_get, get_resp) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid}"),
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK, "{get_resp}");
    assert_eq!(get_resp["action"]["state"], "claimed");

    let _ = release_tx.send(());
    let (st_exec, exec_resp) = bg_exec.await.expect("join execute task");
    assert_eq!(st_exec, StatusCode::OK, "{exec_resp}");
    assert_eq!(exec_resp["state"], "succeeded");
    assert_eq!(exec_resp["externalRef"], "evt-crash-1");
    assert_eq!(provider.write_count(), 1);

    h.shutdown().await;
}

#[tokio::test]
async fn duplicate_preproposed_actions_and_confirm_repeat_edit_enforce_dedup() {
    let h = TestHarness::start("dedup-preproposed").await;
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

    let payload = json!({
        "to": ["dedup@example.test"],
        "subject": "Pre-proposed duplicate guard",
        "body": "Only one send without confirmRepeat"
    });

    let action_a = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "local_only",
        payload.clone(),
    )
    .await;
    let action_b = propose_and_request_approval(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        "local_only",
        payload.clone(),
    )
    .await;
    let (st_c, prop_c) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.gmail_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "deviceScope": "local_only",
            "payload": payload.clone()
        })),
    )
    .await;
    assert_eq!(st_c, StatusCode::CREATED, "{prop_c}");
    let cid = prop_c["action"]["actionId"].as_str().unwrap().to_string();

    let aid_a = action_a["actionId"].as_str().unwrap();
    let proof_a = bound_body(&action_a);
    let aid_b = action_b["actionId"].as_str().unwrap();
    let proof_b = bound_body(&action_b);

    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_a}/approve"),
        Some(proof_a.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_b}/approve"),
        Some(proof_b.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st_ea, resp_ea) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_a}/execute"),
        Some(proof_a),
    )
    .await;
    assert_eq!(st_ea, StatusCode::OK, "{resp_ea}");
    assert_eq!(resp_ea["state"], "succeeded");
    assert_eq!(provider.write_count(), 1);

    let (st_eb, resp_eb) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid_b}/execute"),
        Some(proof_b),
    )
    .await;
    assert_eq!(st_eb, StatusCode::CONFLICT, "{resp_eb}");
    assert_eq!(resp_eb["error"]["code"], "effect_already_succeeded");
    assert_eq!(provider.write_count(), 1);

    let (st_req_c, req_c_err) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cid}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_req_c, StatusCode::CONFLICT, "{req_c_err}");
    assert_eq!(req_c_err["error"]["code"], "effect_already_succeeded");

    let (st_edit_c, edit_c_resp) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/actions/{cid}"),
        Some(json!({
            "payload": payload.clone(),
            "confirmRepeat": true
        })),
    )
    .await;
    assert_eq!(st_edit_c, StatusCode::OK, "{edit_c_resp}");
    assert_eq!(edit_c_resp["action"]["confirmRepeat"], true);

    let (st_edit_keep, edit_keep_resp) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/actions/{cid}"),
        Some(json!({ "payload": payload })),
    )
    .await;
    assert_eq!(st_edit_keep, StatusCode::OK, "{edit_keep_resp}");
    assert_eq!(edit_keep_resp["action"]["confirmRepeat"], true);

    let (st_rc2, rc2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cid}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_rc2, StatusCode::OK, "{rc2}");
    let proof_c = bound_body(&rc2["action"]);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cid}/approve"),
        Some(proof_c.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st_ec, resp_ec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{cid}/execute"),
        Some(proof_c),
    )
    .await;
    assert_eq!(st_ec, StatusCode::OK, "{resp_ec}");
    assert_eq!(resp_ec["state"], "succeeded");
    assert_eq!(provider.write_count(), 2);

    h.shutdown().await;
}

async fn register_phones(h: &TestHarness) -> Pushes {
    let (config, captured) = start_fake_push(&h.root, Arc::default()).await;
    h.server.set_mobile_push_config_override(Some(config));
    for (device, platform) in [("dev-ios", "apns"), ("dev-android", "fcm")] {
        let bearer = pair_mobile_device(h.port(), "mobile:standard", device).await;
        let (st, registered) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(&bearer),
            Some(json!({ "platform": platform, "token": format!("{platform}-personal") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{registered}");
    }
    captured
}

fn announced(h: &TestHarness) -> Vec<Value> {
    let events = created_events(h);
    let raw = json!(events).to_string();
    for private in PRIVATE_WORDS {
        assert!(!raw.contains(private), "{private} leaked: {raw}");
    }
    events
}

fn created_events(h: &TestHarness) -> Vec<Value> {
    h.db()
        .with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT payload FROM events WHERE type = 'bot.approval.created' ORDER BY seq",
            )?;
            let rows = stmt
                .query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            Ok(rows)
        })
        .expect("read events")
        .iter()
        .map(|raw| serde_json::from_str(raw).expect("event payload"))
        .collect()
}

fn announcement(action: &Value, bot_id: &str, conversation_id: &str) -> Value {
    json!({
        "approvalId": action["approvalId"],
        "botId": bot_id,
        "runId": conversation_id,
        "actionId": action["actionId"],
    })
}

async fn assert_pushed_once_per_phone(
    captured: &Pushes,
    announcements: &[Value],
    names: &HashMap<String, String>,
) {
    let expected: Vec<(&str, &Value)> = announcements
        .iter()
        .flat_map(|announcement| PHONE_PATHS.map(|path| (path, announcement)))
        .collect();
    assert_pushed(captured, &expected, names).await;
}

async fn assert_pushed(
    captured: &Pushes,
    expected: &[(&str, &Value)],
    names: &HashMap<String, String>,
) {
    let mut expected: Vec<(String, String, String)> = expected
        .iter()
        .map(|(path, announcement)| {
            let approval_id = announcement["approvalId"].as_str().expect("approvalId");
            let bot = announcement["botId"].as_str().expect("botId");
            (
                (*path).to_string(),
                format!("apr:{approval_id}"),
                format!("{}: 보내기 승인 필요", names[bot]),
            )
        })
        .collect();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(10);
    while captured.lock().expect("pushes").len() < expected.len()
        && tokio::time::Instant::now() < deadline
    {
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    tokio::time::sleep(std::time::Duration::from_millis(300)).await;

    let pushes = captured.lock().expect("pushes").clone();
    let mut delivered: Vec<(String, String, String)> = pushes
        .iter()
        .map(|(path, push)| {
            let (card, text) = if path == "/fcm/send" {
                (
                    &push["message"]["data"]["cardId"],
                    &push["message"]["notification"]["body"],
                )
            } else {
                (&push["cardId"], &push["aps"]["alert"]["body"])
            };
            (
                path.clone(),
                card.as_str().expect("cardId").to_string(),
                text.as_str().expect("text").to_string(),
            )
        })
        .collect();
    delivered.sort();
    expected.sort();
    assert_eq!(delivered, expected);
    let raw = json!(pushes).to_string();
    for private in PRIVATE_WORDS {
        assert!(!raw.contains(private), "{private} leaked: {raw}");
    }
}

fn private_mail(label: &str) -> Value {
    json!({
        "to": [PRIVATE_WORDS[0]],
        "cc": [],
        "subject": PRIVATE_WORDS[1],
        "body": format!("{} {label}", PRIVATE_WORDS[2]),
    })
}

async fn propose_mail(h: &TestHarness, scope: &SeededScope, label: &str) -> String {
    propose_mail_for(h, scope, label, "owner_devices").await
}

async fn propose_mail_for(
    h: &TestHarness,
    scope: &SeededScope,
    label: &str,
    device_scope: &str,
) -> String {
    let (st, proposed) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": scope.gmail_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "deviceScope": device_scope,
            "payload": private_mail(label)
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{label}: {proposed}");
    proposed["action"]["actionId"]
        .as_str()
        .expect("actionId")
        .to_string()
}

async fn draft_mail(h: &TestHarness, scope: &SeededScope, label: &str) -> String {
    let (st, created) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": scope.gmail_conn_id,
            "botId": scope.bot_id,
            "conversationId": scope.conversation_id,
            "actionKind": "mail.send",
            "payload": private_mail(label)
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{label}: {created}");
    created["draft"]["draftId"]
        .as_str()
        .expect("draftId")
        .to_string()
}

async fn action_step(h: &TestHarness, action_id: &str, step: &str) -> (StatusCode, Value) {
    owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/{step}"),
        Some(json!({})),
    )
    .await
}

async fn request_draft_send(h: &TestHarness, draft_id: &str) -> (StatusCode, Value) {
    request_draft_send_for(h, draft_id, "owner_devices").await
}

async fn request_draft_send_for(
    h: &TestHarness,
    draft_id: &str,
    device_scope: &str,
) -> (StatusCode, Value) {
    owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{draft_id}/request-send"),
        Some(json!({ "deviceScope": device_scope })),
    )
    .await
}

async fn grant_mail(h: &TestHarness, scope: &SeededScope, allow: bool) {
    let (st, granted) = grant_action(
        h.port(),
        &scope.gmail_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "mail.send",
        allow,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{granted}");
}

#[tokio::test]
async fn personal_approvals_reach_screens_and_phones_once_for_every_provider() {
    let h = TestHarness::start("announce-providers").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let mut scope = seed_personal_scope(&h, provider.addr).await;
    let captured = register_phones(&h).await;

    let mut expected = Vec::new();
    let mut names = HashMap::new();
    for provider_id in KNOWN_PROVIDER_IDS.iter().chain(&[UNSEEN_PROVIDER]) {
        let unseen = *provider_id == UNSEEN_PROVIDER;
        let name = format!("Mail {provider_id}");
        let (st, created) = owner_req(
            h.port(),
            "POST",
            "/api/bots",
            Some(json!({
                "displayName": name,
                "role": "engineer",
                "agentHarness": if unseen { "claude" } else { *provider_id },
                "model": "offline-model"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider_id}: {created}");
        scope.bot_id = created["bot"]["botId"].as_str().expect("botId").to_string();
        scope.conversation_id = format!("conv-{}", scope.bot_id);
        h.db()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO bot_conversations \
                     (conversation_id, bot_id, title, created_at, updated_at) \
                     VALUES (?1, ?2, 'Private', ?3, ?3)",
                    af_desk_db::rusqlite::params![
                        &scope.conversation_id,
                        &scope.bot_id,
                        now_millis()
                    ],
                )?;
                if unseen {
                    let renamed = conn.execute(
                        "UPDATE desk_flags SET value = replace(value, '\"claude\"', ?1) \
                         WHERE key = ?2 AND instr(value, '\"claude\"') > 0",
                        [
                            format!("\"{UNSEEN_PROVIDER}\""),
                            format!("bot_provider_pref:{}", scope.bot_id),
                        ],
                    )?;
                    assert_eq!(renamed, 1);
                }
                Ok(())
            })
            .expect("prepare the bot");
        names.insert(scope.bot_id.clone(), name);
        grant_mail(&h, &scope, true).await;

        let action_id = propose_mail(&h, &scope, provider_id).await;
        let draft_id = draft_mail(&h, &scope, &format!("draft {provider_id}")).await;
        assert_eq!(announced(&h), expected, "{provider_id}: only a draft yet");

        let (st, asked) = action_step(&h, &action_id, "request-approval").await;
        assert_eq!(st, StatusCode::OK, "{provider_id}: {asked}");
        let (st, sent) = request_draft_send(&h, &draft_id).await;
        assert_eq!(st, StatusCode::OK, "{provider_id}: {sent}");
        for action in [&asked["action"], &sent["action"]] {
            assert_eq!(action["state"], "pending_approval", "{provider_id}");
            expected.push(announcement(action, &scope.bot_id, &scope.conversation_id));
        }
        assert_eq!(announced(&h), expected, "{provider_id}");
    }
    assert_eq!(expected.len(), (KNOWN_PROVIDER_IDS.len() + 1) * 2);
    assert_pushed_once_per_phone(&captured, &expected, &names).await;
    assert_eq!(provider.write_count(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn refused_unsaved_and_repeated_personal_requests_are_not_announced() {
    let h = TestHarness::start("announce-negative").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;
    let captured = register_phones(&h).await;
    let names = HashMap::from([(scope.bot_id.clone(), "PA13 Action Bot".to_string())]);

    let (st, kept_open) = grant_action(
        h.port(),
        &scope.slack_conn_id,
        &scope.bot_id,
        &scope.conversation_id,
        "channel.send",
        true,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{kept_open}");
    grant_mail(&h, &scope, true).await;
    let refused_action = propose_mail(&h, &scope, "refused").await;
    let refused_draft = draft_mail(&h, &scope, "refused").await;
    grant_mail(&h, &scope, false).await;
    let (st, refused) = action_step(&h, &refused_action, "request-approval").await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "action_not_proposed");
    let (st, refused) = request_draft_send(&h, &refused_draft).await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{refused}");
    assert_eq!(refused["error"]["code"], "personal_action_denied");
    assert_eq!(announced(&h), Vec::<Value>::new());

    grant_mail(&h, &scope, true).await;
    let action_id = propose_mail(&h, &scope, "saved later").await;
    let draft_id = draft_mail(&h, &scope, "saved later").await;
    h.db()
        .with_conn(|conn| {
            conn.execute_batch(
                "CREATE TRIGGER fail_approval_audit BEFORE INSERT ON personal_action_audit \
                 WHEN NEW.event_kind = 'approval_requested' \
                 BEGIN SELECT RAISE(ABORT, 'injected_audit_failure'); END;",
            )?;
            Ok(())
        })
        .expect("arm the failure");
    let (st, unsaved) = action_step(&h, &action_id, "request-approval").await;
    assert!(st.is_server_error(), "{st}: {unsaved}");
    let (st, unsaved) = request_draft_send(&h, &draft_id).await;
    assert!(st.is_server_error(), "{st}: {unsaved}");
    assert_eq!(announced(&h), Vec::<Value>::new());
    let saved: i64 = h
        .db()
        .with_conn(|conn| {
            conn.execute_batch("DROP TRIGGER fail_approval_audit;")?;
            Ok(conn.query_row("SELECT COUNT(*) FROM bot_approvals", [], |r| r.get(0))?)
        })
        .expect("disarm the failure");
    assert_eq!(saved, 0);

    let (st, asked) = action_step(&h, &action_id, "request-approval").await;
    assert_eq!(st, StatusCode::OK, "{asked}");
    let (st, sent) = request_draft_send(&h, &draft_id).await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    let mut expected: Vec<Value> = [&asked["action"], &sent["action"]]
        .map(|action| announcement(action, &scope.bot_id, &scope.conversation_id))
        .into();
    assert_eq!(announced(&h), expected);

    let (st, repeated) = action_step(&h, &action_id, "request-approval").await;
    assert_eq!(st, StatusCode::CONFLICT, "{repeated}");
    for action in [&asked["action"], &sent["action"]] {
        let id = action["actionId"].as_str().expect("actionId");
        let (st, approved) = owner_req(
            h.port(),
            "POST",
            &format!("/api/personal-connections/actions/{id}/approve"),
            Some(bound_body(action)),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{approved}");
        let (st, answered) = action_step(&h, id, "request-approval").await;
        assert_eq!(st, StatusCode::CONFLICT, "{answered}");
    }
    let rejected_id = propose_mail(&h, &scope, "rejected").await;
    let (st, rejected) = action_step(&h, &rejected_id, "reject").await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    let (st, answered) = action_step(&h, &rejected_id, "request-approval").await;
    assert_eq!(st, StatusCode::CONFLICT, "{answered}");
    assert_eq!(announced(&h), expected);

    let (st, renewed) = request_draft_send(&h, &draft_id).await;
    assert_eq!(st, StatusCode::OK, "{renewed}");
    assert_ne!(
        renewed["action"]["approvalId"],
        sent["action"]["approvalId"]
    );
    expected.push(announcement(
        &renewed["action"],
        &scope.bot_id,
        &scope.conversation_id,
    ));
    assert_eq!(announced(&h), expected);
    assert_pushed_once_per_phone(&captured, &expected, &names).await;
    assert_eq!(provider.write_count(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn personal_approval_pushes_only_reach_phones_that_may_decide() {
    let h = TestHarness::start("announce-device-scope").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;
    let captured = register_phones(&h).await;
    let names = HashMap::from([(scope.bot_id.clone(), "PA13 Action Bot".to_string())]);
    let ios = h
        .db()
        .list_mobile_push_tokens()
        .expect("push tokens")
        .into_iter()
        .find(|entry| entry.platform == "apns")
        .expect("ios phone")
        .device_id;

    pair_mobile_device(h.port(), "mobile:readonly", "dev-readonly").await;
    let (st, listed) = owner_req(h.port(), "GET", "/api/mobile/devices", None).await;
    assert_eq!(st, StatusCode::OK, "{listed}");
    let readonly = listed["devices"]
        .as_array()
        .expect("devices")
        .iter()
        .find(|device| device["scope"] == "mobile:readonly")
        .and_then(|device| device["id"].as_str())
        .expect("readonly phone")
        .to_string();
    h.db()
        .upsert_mobile_push_token(&readonly, "apns", "apns-readonly")
        .expect("readonly push token");

    let mut projects = Vec::new();
    for name in ["inside", "outside"] {
        let repo = h.root.join(name);
        fs::create_dir_all(repo.join(".git")).expect("create repo");
        let (st, created) = owner_req(
            h.port(),
            "POST",
            "/api/projects",
            Some(json!({ "path": repo.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {created}");
        let project = created["project"]["id"].as_str().expect("project id");
        let request =
            json!({ "allowLoopback": true, "scope": "mobile:standard", "projectIds": [project] });
        let bearer = pair_phone(h.port(), request, &format!("dev-{name}")).await;
        let (st, registered) = send_http(
            h.port(),
            "POST",
            "/api/mobile/push-token",
            Some(&bearer),
            Some(json!({ "platform": "apns", "token": format!("apns-{name}") })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{name}: {registered}");
        projects.push(project.to_string());
    }
    h.db()
        .set_policy_flag(&format!("bot_project_id:{}", scope.bot_id), &projects[0])
        .expect("bot project");

    grant_mail(&h, &scope, true).await;
    let ios_only = format!("device:{ios}");
    let mut announcements = Vec::new();
    for (device_scope, paths) in [
        ("local_only", Vec::new()),
        (ios_only.as_str(), vec![PHONE_PATHS[0]]),
        (
            "owner_devices",
            [PHONE_PATHS.as_slice(), &["/3/device/apns-inside"]].concat(),
        ),
    ] {
        let action_id = propose_mail_for(&h, &scope, device_scope, device_scope).await;
        let (st, asked) = action_step(&h, &action_id, "request-approval").await;
        assert_eq!(st, StatusCode::OK, "{device_scope}: {asked}");
        let draft_id = draft_mail(&h, &scope, &format!("draft {device_scope}")).await;
        let (st, sent) = request_draft_send_for(&h, &draft_id, device_scope).await;
        assert_eq!(st, StatusCode::OK, "{device_scope}: {sent}");
        for action in [&asked["action"], &sent["action"]] {
            announcements.push((
                paths.clone(),
                announcement(action, &scope.bot_id, &scope.conversation_id),
            ));
        }
    }

    let on_screens: Vec<Value> = announcements.iter().map(|(_, ev)| ev.clone()).collect();
    assert_eq!(announced(&h), on_screens);
    let expected: Vec<(&str, &Value)> = announcements
        .iter()
        .flat_map(|(paths, ev)| paths.iter().map(move |path| (*path, ev)))
        .collect();
    assert_pushed(&captured, &expected, &names).await;

    h.shutdown().await;
}

#[tokio::test]
async fn project_limited_phones_read_only_their_own_bots_personal_actions() {
    let h = TestHarness::start("read-project-scope").await;
    let provider = MutableSyntheticProvider::start(ProviderWriteMode::Normal).await;
    let scope = seed_personal_scope(&h, provider.addr).await;

    let any = pair_mobile_device(h.port(), "mobile:standard", "dev-any").await;
    let mut phones = vec![(any, true)];
    for (name, holds_bot) in [("inside", true), ("outside", false)] {
        let repo = h.root.join(name);
        fs::create_dir_all(repo.join(".git")).expect("create repo");
        let (st, created) = owner_req(
            h.port(),
            "POST",
            "/api/projects",
            Some(json!({ "path": repo.to_string_lossy() })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{name}: {created}");
        let project = created["project"]["id"].as_str().expect("project id");
        if holds_bot {
            h.db()
                .set_policy_flag(&format!("bot_project_id:{}", scope.bot_id), project)
                .expect("bot project");
        }
        let request =
            json!({ "allowLoopback": true, "scope": "mobile:standard", "projectIds": [project] });
        let bearer = pair_phone(h.port(), request, &format!("dev-{name}")).await;
        phones.push((bearer, holds_bot));
    }

    grant_mail(&h, &scope, true).await;
    let action_id = propose_mail(&h, &scope, "scoped read").await;
    let root = "/api/personal-connections/actions";
    for (bearer, visible) in phones {
        let (st, listed) = send_http(h.port(), "GET", root, Some(&bearer), None).await;
        assert_eq!(st, StatusCode::OK, "{listed}");
        let ids: Vec<&str> = listed["actions"]
            .as_array()
            .expect("actions")
            .iter()
            .filter_map(|action| action["actionId"].as_str())
            .collect();
        let expected = if visible {
            vec![action_id.as_str()]
        } else {
            Vec::new()
        };
        assert_eq!(ids, expected);

        for path in [
            format!("{root}/{action_id}"),
            format!("{root}/{action_id}/audit"),
        ] {
            let (st, body) = send_http(h.port(), "GET", &path, Some(&bearer), None).await;
            if visible {
                assert_eq!(st, StatusCode::OK, "{path}: {body}");
            } else {
                assert_eq!(st, StatusCode::NOT_FOUND, "{path}: {body}");
                assert_eq!(body["error"]["code"], "personal_action_not_found");
            }
        }
    }

    h.shutdown().await;
}
