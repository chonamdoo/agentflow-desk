#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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

const TOKEN: &str = "pa14-personal-calendar-create-token-0123456789";
const READ_SCOPE: &str = "https://www.googleapis.com/auth/calendar.freebusy";
const WRITE_SCOPE: &str = "https://www.googleapis.com/auth/calendar.events";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-pa14-{label}-{}-{nanos}-{seq}",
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
            version: "0.7.14-pa14".to_string(),
            instance_id: "pa14-inst".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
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

async fn hit_loopback_callback(redirect_uri: &str, query: &str) -> StatusCode {
    let parsed = url::Url::parse(redirect_uri).expect("parse redirect uri");
    let host = parsed.host_str().expect("host");
    let port = parsed.port().expect("port");
    let stream = TcpStream::connect((host, port))
        .await
        .expect("connect callback");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("callback handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::GET)
        .uri(format!("{}?{query}", parsed.path()))
        .header("host", format!("{host}:{port}"))
        .body(Full::new(Bytes::new()))
        .expect("callback req");
    sender
        .send_request(req)
        .await
        .expect("send callback")
        .status()
}

#[derive(Clone, Copy)]
enum CreateMode {
    Normal,
    DropAfterWrite,
    StallAfterWrite,
}

#[derive(Clone)]
struct StoredEvent {
    calendar_id: String,
    id: String,
    effect_id: String,
    html_link: String,
    start: Value,
    end: Value,
    attendees: Vec<String>,
    send_updates: String,
    summary: String,
    reminders: Value,
}

#[derive(Default)]
struct CalendarProviderState {
    busy_blocks: Vec<(String, String)>,
    freebusy_requests: Vec<Value>,
    events: Vec<StoredEvent>,
    invite_count: usize,
    token_scopes: HashMap<String, String>,
    token_sub: String,
}

struct SyntheticGoogleCalendar {
    addr: SocketAddr,
    mode: Arc<Mutex<CreateMode>>,
    create_count: Arc<AtomicUsize>,
    lookup_count: Arc<AtomicUsize>,
    state: Arc<Mutex<CalendarProviderState>>,
    stall_entered: Arc<Mutex<Option<oneshot::Sender<()>>>>,
    stall_release: Arc<Mutex<Option<oneshot::Receiver<()>>>>,
    shutdown_tx: Option<oneshot::Sender<()>>,
}

impl SyntheticGoogleCalendar {
    async fn start(sub: &str) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind synthetic calendar");
        let addr = listener.local_addr().expect("addr");
        let mode = Arc::new(Mutex::new(CreateMode::Normal));
        let create_count = Arc::new(AtomicUsize::new(0));
        let lookup_count = Arc::new(AtomicUsize::new(0));
        let mut init = CalendarProviderState {
            token_sub: sub.to_string(),
            ..Default::default()
        };
        init.token_scopes
            .insert("read-code".into(), format!("openid {READ_SCOPE}"));
        init.token_scopes.insert(
            "write-code".into(),
            format!("openid {READ_SCOPE} {WRITE_SCOPE}"),
        );
        init.token_scopes
            .insert("write-downgraded".into(), format!("openid {READ_SCOPE}"));
        let state = Arc::new(Mutex::new(init));
        let stall_entered: Arc<Mutex<Option<oneshot::Sender<()>>>> = Arc::new(Mutex::new(None));
        let stall_release: Arc<Mutex<Option<oneshot::Receiver<()>>>> = Arc::new(Mutex::new(None));

        let m_bg = Arc::clone(&mode);
        let c_bg = Arc::clone(&create_count);
        let l_bg = Arc::clone(&lookup_count);
        let s_bg = Arc::clone(&state);
        let se_bg = Arc::clone(&stall_entered);
        let sr_bg = Arc::clone(&stall_release);
        let (tx, mut rx) = oneshot::channel::<()>();

        tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = &mut rx => break,
                    accept = listener.accept() => {
                        let Ok((stream, _)) = accept else { break; };
                        let m = Arc::clone(&m_bg);
                        let c = Arc::clone(&c_bg);
                        let l = Arc::clone(&l_bg);
                        let s = Arc::clone(&s_bg);
                        let se = Arc::clone(&se_bg);
                        let sr = Arc::clone(&sr_bg);
                        tokio::spawn(async move {
                            let io = TokioIo::new(stream);
                            let svc = hyper::service::service_fn(move |req: Request<hyper::body::Incoming>| {
                                let m = Arc::clone(&m);
                                let c = Arc::clone(&c);
                                let l = Arc::clone(&l);
                                let s = Arc::clone(&s);
                                let se = Arc::clone(&se);
                                let sr = Arc::clone(&sr);
                                async move {
                                    let method = req.method().clone();
                                    let path = req.uri().path().to_string();
                                    let query = req.uri().query().unwrap_or("").to_string();
                                    let query_map: HashMap<String, String> =
                                        url::form_urlencoded::parse(query.as_bytes())
                                            .into_owned()
                                            .collect();
                                    let raw = req
                                        .into_body()
                                        .collect()
                                        .await
                                        .map(|b| b.to_bytes())
                                        .unwrap_or_default();

                                    if method == Method::POST && path == "/token" {
                                        let form: HashMap<String, String> =
                                            url::form_urlencoded::parse(&raw)
                                                .into_owned()
                                                .collect();
                                        let code = form.get("code").cloned().unwrap_or_default();
                                        let guard = s.lock().expect("lock state");
                                        let scope = guard
                                            .token_scopes
                                            .get(&code)
                                            .cloned()
                                            .unwrap_or_else(|| format!("openid {READ_SCOPE}"));
                                        let body = json!({
                                            "token_type": "Bearer",
                                            "access_token": format!("tok-{code}"),
                                            "refresh_token": format!("ref-{code}"),
                                            "expires_in": 3600,
                                            "scope": scope
                                        });
                                        return Ok::<_, hyper::Error>(
                                            Response::builder()
                                                .status(StatusCode::OK)
                                                .header("content-type", "application/json")
                                                .body(Full::new(Bytes::from(body.to_string())))
                                                .expect("token resp"),
                                        );
                                    }

                                    if method == Method::GET && path == "/v1/userinfo" {
                                        let sub = s.lock().expect("lock state").token_sub.clone();
                                        let body = json!({ "sub": sub });
                                        return Ok(Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(body.to_string())))
                                            .expect("userinfo resp"));
                                    }

                                    if method == Method::POST && path == "/calendar/v3/freeBusy" {
                                        let parsed: Value =
                                            serde_json::from_slice(&raw).unwrap_or(Value::Null);
                                        let mut guard = s.lock().expect("lock state");
                                        guard.freebusy_requests.push(parsed.clone());
                                        let busy: Vec<Value> = guard
                                            .busy_blocks
                                            .iter()
                                            .map(|(st, en)| json!({ "start": st, "end": en }))
                                            .collect();
                                        let mut cals = serde_json::Map::new();
                                        if let Some(items) =
                                            parsed.get("items").and_then(Value::as_array)
                                        {
                                            for item in items {
                                                if let Some(cid) =
                                                    item.get("id").and_then(Value::as_str)
                                                {
                                                    cals.insert(
                                                        cid.to_string(),
                                                        json!({ "busy": busy }),
                                                    );
                                                }
                                            }
                                        }
                                        let body = json!({
                                            "kind": "calendar#freeBusy",
                                            "timeMin": parsed["timeMin"],
                                            "timeMax": parsed["timeMax"],
                                            "calendars": cals
                                        });
                                        return Ok(Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(body.to_string())))
                                            .expect("freebusy resp"));
                                    }

                                    if method == Method::GET
                                        && let Some(rest) =
                                            path.strip_prefix("/calendar/v3/calendars/")
                                        && let Some(cal_id) = rest.strip_suffix("/events")
                                    {
                                        l.fetch_add(1, Ordering::SeqCst);
                                        let prop = query_map
                                            .get("privateExtendedProperty")
                                            .map(String::as_str)
                                            .unwrap_or("");
                                        let wanted =
                                            prop.strip_prefix("afEffectId=").unwrap_or("");
                                        let guard = s.lock().expect("lock state");
                                        let items: Vec<Value> = guard
                                            .events
                                            .iter()
                                            .filter(|e| {
                                                e.calendar_id == cal_id && e.effect_id == wanted
                                            })
                                            .map(|e| {
                                                json!({
                                                    "id": e.id,
                                                    "htmlLink": e.html_link,
                                                    "summary": e.summary,
                                                    "start": e.start,
                                                    "end": e.end,
                                                    "extendedProperties": {
                                                        "private": { "afEffectId": e.effect_id }
                                                    }
                                                })
                                            })
                                            .collect();
                                        let body = json!({ "items": items });
                                        return Ok(Response::builder()
                                            .status(StatusCode::OK)
                                            .header("content-type", "application/json")
                                            .body(Full::new(Bytes::from(body.to_string())))
                                            .expect("events list resp"));
                                    }

                                    if method == Method::POST
                                        && let Some(rest) =
                                            path.strip_prefix("/calendar/v3/calendars/")
                                        && let Some(cal_id) = rest.strip_suffix("/events")
                                    {
                                        let parsed: Value =
                                            serde_json::from_slice(&raw).unwrap_or(Value::Null);
                                        let n = c.fetch_add(1, Ordering::SeqCst) + 1;
                                        let id = format!("gcal-evt-{n}");
                                        let html_link = format!(
                                            "https://calendar.google.com/calendar/event?eid={id}"
                                        );
                                        let effect_id = parsed
                                            .pointer("/extendedProperties/private/afEffectId")
                                            .and_then(Value::as_str)
                                            .unwrap_or("")
                                            .to_string();
                                        let send_updates = query_map
                                            .get("sendUpdates")
                                            .cloned()
                                            .unwrap_or_else(|| "none".to_string());
                                        let attendees: Vec<String> = parsed
                                            .get("attendees")
                                            .and_then(Value::as_array)
                                            .map(|arr| {
                                                arr.iter()
                                                    .filter_map(|v| {
                                                        v.get("email")
                                                            .and_then(Value::as_str)
                                                            .map(str::to_string)
                                                    })
                                                    .collect()
                                            })
                                            .unwrap_or_default();
                                        let ev = StoredEvent {
                                            calendar_id: cal_id.to_string(),
                                            id: id.clone(),
                                            effect_id: effect_id.clone(),
                                            html_link: html_link.clone(),
                                            start: parsed["start"].clone(),
                                            end: parsed["end"].clone(),
                                            attendees: attendees.clone(),
                                            send_updates: send_updates.clone(),
                                            summary: parsed["summary"]
                                                .as_str()
                                                .unwrap_or("")
                                                .to_string(),
                                            reminders: parsed["reminders"].clone(),
                                        };
                                        {
                                            let mut guard = s.lock().expect("lock state");
                                            if send_updates == "all" {
                                                guard.invite_count += attendees.len();
                                            }
                                            guard.events.push(ev.clone());
                                        }
                                        let cur_mode = *m.lock().expect("lock mode");
                                        return match cur_mode {
                                            CreateMode::DropAfterWrite => Ok(Response::builder()
                                                .status(StatusCode::BAD_GATEWAY)
                                                .body(Full::new(Bytes::from("response dropped")))
                                                .expect("drop resp")),
                                            CreateMode::StallAfterWrite => {
                                                if let Some(sig) =
                                                    se.lock().expect("lock se").take()
                                                {
                                                    let _ = sig.send(());
                                                }
                                                let rel = sr.lock().expect("lock sr").take();
                                                if let Some(rx) = rel {
                                                    let _ = tokio::time::timeout(
                                                        std::time::Duration::from_secs(30),
                                                        rx,
                                                    )
                                                    .await;
                                                } else {
                                                    tokio::time::sleep(
                                                        std::time::Duration::from_secs(30),
                                                    )
                                                    .await;
                                                }
                                                let body = json!({
                                                    "id": ev.id,
                                                    "htmlLink": ev.html_link,
                                                    "start": ev.start,
                                                    "end": ev.end,
                                                    "extendedProperties": {
                                                        "private": { "afEffectId": ev.effect_id }
                                                    }
                                                });
                                                Ok(Response::builder()
                                                    .status(StatusCode::OK)
                                                    .header("content-type", "application/json")
                                                    .body(Full::new(Bytes::from(body.to_string())))
                                                    .expect("late resp"))
                                            }
                                            CreateMode::Normal => {
                                                let body = json!({
                                                    "id": ev.id,
                                                    "htmlLink": ev.html_link,
                                                    "start": ev.start,
                                                    "end": ev.end,
                                                    "extendedProperties": {
                                                        "private": { "afEffectId": ev.effect_id }
                                                    }
                                                });
                                                Ok(Response::builder()
                                                    .status(StatusCode::OK)
                                                    .header("content-type", "application/json")
                                                    .body(Full::new(Bytes::from(body.to_string())))
                                                    .expect("create resp"))
                                            }
                                        };
                                    }

                                    Ok(Response::builder()
                                        .status(StatusCode::NOT_FOUND)
                                        .body(Full::new(Bytes::from("{}")))
                                        .expect("404 resp"))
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
            create_count,
            lookup_count,
            state,
            stall_entered,
            stall_release,
            shutdown_tx: Some(tx),
        }
    }

    fn arm_stall(&self) -> (oneshot::Receiver<()>, oneshot::Sender<()>) {
        let (etx, erx) = oneshot::channel();
        let (rtx, rrx) = oneshot::channel();
        *self.stall_entered.lock().expect("lock se") = Some(etx);
        *self.stall_release.lock().expect("lock sr") = Some(rrx);
        (erx, rtx)
    }

    fn attach(&self, server: &RunningServer) {
        server.set_connector_egress_override("connector.test.example:80", self.addr);
    }

    fn set_mode(&self, next: CreateMode) {
        *self.mode.lock().expect("lock mode") = next;
    }

    fn set_busy(&self, blocks: Vec<(&str, &str)>) {
        self.state.lock().expect("lock state").busy_blocks = blocks
            .into_iter()
            .map(|(a, b)| (a.to_string(), b.to_string()))
            .collect();
    }

    fn creations(&self) -> usize {
        self.create_count.load(Ordering::SeqCst)
    }

    fn invites(&self) -> usize {
        self.state.lock().expect("lock state").invite_count
    }

    fn last_event(&self) -> Option<StoredEvent> {
        self.state
            .lock()
            .expect("lock state")
            .events
            .last()
            .cloned()
    }
}

impl Drop for SyntheticGoogleCalendar {
    fn drop(&mut self) {
        if let Some(tx) = self.shutdown_tx.take() {
            let _ = tx.send(());
        }
    }
}

async fn seed_bot_and_conversation(h: &TestHarness) -> (String, String) {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let (st, bot_resp) = owner_req(
        h.port(),
        "POST",
        "/api/bots",
        Some(json!({
            "slug": format!("pa14-cal-bot-{seq}"),
            "displayName": "PA14 Calendar Bot",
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
    let conv_id = format!("conv-pa14-{seq}");
    let now = now_millis();
    let db = h.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
             VALUES (?1, ?2, 'PA14 Direct', ?3, ?3)",
            af_desk_db::rusqlite::params![&conv_id, &bot_id, now],
        )?;
        Ok(())
    })
    .expect("seed conversation");
    (bot_id, conv_id)
}

async fn oauth_connect_calendar(
    port: u16,
    cid: &str,
    write_scope: bool,
    connection_id: Option<&str>,
    code: &str,
) -> (StatusCode, Value) {
    let mut start_body = json!({
        "personal": true,
        "kind": "google_calendar",
        "clientId": "pa14-client",
        "writeScope": write_scope
    });
    if let Some(id) = connection_id {
        start_body["connectionId"] = Value::String(id.to_string());
    }
    let (st, flow) = owner_req(
        port,
        "POST",
        &format!("/api/connectors/{cid}/oauth/start"),
        Some(start_body),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "oauth start failed: {flow}");
    let url = url::Url::parse(flow["authorizeUrl"].as_str().expect("authorizeUrl")).unwrap();
    let params: HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(params["include_granted_scopes"], "false");
    if write_scope {
        assert_eq!(flow["scopes"], json!(["openid", READ_SCOPE, WRITE_SCOPE]));
        assert_eq!(
            params["scope"],
            format!("openid {READ_SCOPE} {WRITE_SCOPE}")
        );
    } else {
        assert_eq!(flow["scopes"], json!(["openid", READ_SCOPE]));
        assert_eq!(params["scope"], format!("openid {READ_SCOPE}"));
    }
    let state = flow["state"].as_str().expect("state");
    let redirect = flow["redirectUri"].as_str().expect("redirectUri");
    let cb_status = hit_loopback_callback(redirect, &format!("state={state}&code={code}")).await;
    assert_eq!(cb_status, StatusCode::OK);
    owner_req(
        port,
        "POST",
        &format!("/api/connectors/{cid}/oauth/complete"),
        Some(json!({
            "personal": true,
            "state": state,
            "session": flow["session"]
        })),
    )
    .await
}

async fn grant_action(
    port: u16,
    conn_id: &str,
    bot_id: &str,
    conv_id: &str,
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
            "actionKind": "calendar.create",
            "allow": allow
        })),
    )
    .await
}

async fn propose_approve_execute(
    port: u16,
    conn_id: &str,
    bot_id: &str,
    conv_id: &str,
    payload: Value,
) -> (Value, StatusCode, Value) {
    let (st, prop) = owner_req(
        port,
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": payload
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "propose failed: {prop}");
    let action_id = prop["action"]["actionId"]
        .as_str()
        .expect("actionId")
        .to_string();

    let (st, req_appr) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "request-approval failed: {req_appr}");
    let action = req_appr["action"].clone();

    let binding = json!({
        "approvalId": action["approvalId"],
        "canonicalPayloadSha256": action["canonicalPayloadSha256"],
        "permissionVersion": action["permissionVersion"],
        "effectId": action["effectId"]
    });
    let (st, appr) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/approve"),
        Some(binding.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve failed: {appr}");

    let (exec_st, exec_body) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{action_id}/execute"),
        Some(binding),
    )
    .await;
    (action, exec_st, exec_body)
}

#[tokio::test]
async fn write_consent_is_separate_and_decline_preserves_existing_read_permission() {
    let h = TestHarness::start("write-consent").await;
    let provider = SyntheticGoogleCalendar::start("google-sub-pa14-1").await;
    provider.attach(&h.server);
    let (bot_id, conv_id) = seed_bot_and_conversation(&h).await;

    let (st, read_conn) =
        oauth_connect_calendar(h.port(), "gcal-pa14-read", false, None, "read-code").await;
    assert_eq!(st, StatusCode::OK, "{read_conn}");
    let conn_id = read_conn["connectionId"]
        .as_str()
        .expect("connectionId")
        .to_string();
    assert_eq!(read_conn["scopes"], json!(["openid", READ_SCOPE]));

    let (st, _) = owner_req(
        h.port(),
        "PUT",
        "/api/personal-connections/chat-permission",
        Some(json!({
            "botId": bot_id,
            "connectorId": conn_id,
            "conversationId": conv_id,
            "operation": "calendar.availability",
            "allow": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let read_req = json!({
        "content": "Check open slots",
        "conversationId": conv_id,
        "personalRead": {
            "connectorId": conn_id,
            "operation": "calendar.availability",
            "requestId": "pa14-read-before",
            "args": {
                "calendars": ["primary"],
                "timeZone": "Asia/Seoul",
                "start": "2026-12-20T13:00:00+09:00",
                "end": "2026-12-20T18:00:00+09:00",
                "minMinutes": 60
            }
        }
    });
    let (st, read_before) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(read_req.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_before}");
    assert_eq!(read_before["result"]["status"], "ok");

    let (st, _) = grant_action(h.port(), &conn_id, &bot_id, &conv_id, true).await;
    assert_eq!(st, StatusCode::OK);

    let (st, denied_scope) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Blocked Read-Only Event",
                "start": "2026-12-20T14:00:00+09:00",
                "end": "2026-12-20T15:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "sendInvites": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_scope}");
    assert_eq!(denied_scope["error"]["code"], "insufficient_scope");
    assert_eq!(provider.creations(), 0);

    let (st, write_flow) = owner_req(
        h.port(),
        "POST",
        "/api/connectors/gcal-pa14-read/oauth/start",
        Some(json!({
            "personal": true,
            "kind": "google_calendar",
            "clientId": "pa14-client",
            "writeScope": true,
            "connectionId": conn_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{write_flow}");
    assert_eq!(
        write_flow["scopes"],
        json!(["openid", READ_SCOPE, WRITE_SCOPE])
    );
    let decline_status = hit_loopback_callback(
        write_flow["redirectUri"].as_str().unwrap(),
        &format!(
            "state={}&error=access_denied",
            write_flow["state"].as_str().unwrap()
        ),
    )
    .await;
    assert_eq!(decline_status, StatusCode::OK);
    let (st, complete_declined) = owner_req(
        h.port(),
        "POST",
        "/api/connectors/gcal-pa14-read/oauth/complete",
        Some(json!({
            "personal": true,
            "state": write_flow["state"],
            "session": write_flow["session"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{complete_declined}");

    let (st, read_after_decline) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(json!({
            "content": "Check open slots after decline",
            "conversationId": conv_id,
            "personalRead": {
                "connectorId": conn_id,
                "operation": "calendar.availability",
                "requestId": "pa14-read-after-decline",
                "args": {
                    "calendars": ["primary"],
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T13:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00",
                    "minMinutes": 60
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_after_decline}");
    assert_eq!(read_after_decline["result"]["status"], "ok");

    let (st, downgraded_resp) = oauth_connect_calendar(
        h.port(),
        "gcal-pa14-read",
        true,
        Some(&conn_id),
        "write-downgraded",
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{downgraded_resp}");
    assert_eq!(downgraded_resp["error"]["code"], "insufficient_scope");
    assert_eq!(provider.creations(), 0);

    let (st, read_after_downgraded) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(json!({
            "content": "Check open slots after downgraded write consent",
            "conversationId": conv_id,
            "personalRead": {
                "connectorId": conn_id,
                "operation": "calendar.availability",
                "requestId": "pa14-read-after-downgraded",
                "args": {
                    "calendars": ["primary"],
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T13:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00",
                    "minMinutes": 60
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_after_downgraded}");
    assert_eq!(read_after_downgraded["result"]["status"], "ok");

    let (st, upgraded) = oauth_connect_calendar(
        h.port(),
        "gcal-pa14-read",
        true,
        Some(&conn_id),
        "write-code",
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{upgraded}");
    assert_eq!(upgraded["connectionId"], conn_id);
    assert_eq!(
        upgraded["scopes"],
        json!(["openid", READ_SCOPE, WRITE_SCOPE])
    );

    let (st, read_after_upgrade) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{bot_id}/messages"),
        Some(json!({
            "content": "Check open slots after upgrade",
            "conversationId": conv_id,
            "personalRead": {
                "connectorId": conn_id,
                "operation": "calendar.availability",
                "requestId": "pa14-read-after-upgrade",
                "args": {
                    "calendars": ["primary"],
                    "timeZone": "Asia/Seoul",
                    "start": "2026-12-20T13:00:00+09:00",
                    "end": "2026-12-20T18:00:00+09:00",
                    "minMinutes": 60
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{read_after_upgrade}");

    let (_action, exec_st, exec_body) = propose_approve_execute(
        h.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Approved Post-Upgrade Event",
            "start": "2026-12-20T14:00:00+09:00",
            "end": "2026-12-20T15:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "sendInvites": false
        }),
    )
    .await;
    assert_eq!(exec_st, StatusCode::OK, "{exec_body}");
    assert_eq!(provider.creations(), 1);

    h.shutdown().await;
}

#[tokio::test]
async fn preview_validation_dst_all_day_midnight_and_scope_boundaries() {
    let h = TestHarness::start("validation-boundaries").await;
    let provider = SyntheticGoogleCalendar::start("google-sub-pa14-2").await;
    provider.attach(&h.server);
    let (bot_id, conv_id) = seed_bot_and_conversation(&h).await;

    let (st, conn) =
        oauth_connect_calendar(h.port(), "gcal-pa14-val", true, None, "write-code").await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    let conn_id = conn["connectionId"]
        .as_str()
        .expect("connectionId")
        .to_string();
    let (st, _) = grant_action(h.port(), &conn_id, &bot_id, &conv_id, true).await;
    assert_eq!(st, StatusCode::OK);

    let (st, ambig) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Ambiguous DST Fall-back",
                "start": "2026-11-01T01:30:00",
                "end": "2026-11-01T02:30:00-05:00",
                "timeZone": "America/New_York",
                "sendInvites": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{ambig}");
    assert_eq!(ambig["error"]["code"], "ambiguous_local_time");
    let msg = ambig["error"]["message"].as_str().unwrap_or("");
    assert!(msg.contains("-04:00") && msg.contains("-05:00"), "{msg}");

    let (st, gap) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Nonexistent DST Spring-forward",
                "start": "2026-03-08T02:30:00",
                "end": "2026-03-08T03:30:00-04:00",
                "timeZone": "America/New_York",
                "sendInvites": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{gap}");
    assert_eq!(gap["error"]["code"], "invalid_local_time");

    let (st, bad_offset) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Mismatched Offset",
                "start": "2026-11-01T01:30:00+09:00",
                "end": "2026-11-01T02:30:00+09:00",
                "timeZone": "America/New_York",
                "sendInvites": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bad_offset}");
    assert_eq!(bad_offset["error"]["code"], "invalid_local_time");

    let (st, recur) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Recurring Rejected",
                "start": "2026-12-21T10:00:00+09:00",
                "end": "2026-12-21T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "recurrence": ["RRULE:FREQ=WEEKLY;COUNT=4"]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{recur}");

    let (st, edit_unsupported) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "eventId": "existing-evt-1",
                "title": "Edit Rejected",
                "start": "2026-12-21T10:00:00+09:00",
                "end": "2026-12-21T11:00:00+09:00",
                "timeZone": "Asia/Seoul"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{edit_unsupported}");
    assert_eq!(provider.creations(), 0);

    let (all_day_action, exec_st, exec_body) = propose_approve_execute(
        h.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Winter Offsite Day",
            "start": "2026-12-24",
            "end": "2026-12-25",
            "timeZone": "Asia/Seoul",
            "allDay": true,
            "attendees": ["team@example.test"],
            "sendInvites": false,
            "reminderMinutes": 30
        }),
    )
    .await;
    assert_eq!(exec_st, StatusCode::OK, "{exec_body}");
    assert_eq!(all_day_action["preview"]["allDay"], true);
    assert_eq!(all_day_action["preview"]["reminderMinutes"], 30);
    assert_eq!(exec_body["confirmedStart"], "2026-12-24");
    assert_eq!(exec_body["confirmedEnd"], "2026-12-25");
    let created_all_day = provider.last_event().expect("all day event");
    assert_eq!(created_all_day.start, json!({ "date": "2026-12-24" }));
    assert_eq!(created_all_day.end, json!({ "date": "2026-12-25" }));
    assert_eq!(created_all_day.send_updates, "none");
    assert_eq!(
        created_all_day.reminders,
        json!({ "useDefault": false, "overrides": [{ "method": "popup", "minutes": 30 }] })
    );
    {
        let guard = provider.state.lock().expect("lock state");
        let last_fb = guard.freebusy_requests.last().expect("freebusy req");
        assert_eq!(last_fb["timeMin"], "2026-12-23T15:00:00Z");
        assert_eq!(last_fb["timeMax"], "2026-12-24T15:00:00Z");
    }

    let (_midnight_action, exec_st, exec_body) = propose_approve_execute(
        h.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Late Night Deployment Window",
            "start": "2026-12-25T23:00:00+09:00",
            "end": "2026-12-26T01:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "sendInvites": false
        }),
    )
    .await;
    assert_eq!(exec_st, StatusCode::OK, "{exec_body}");
    assert_eq!(exec_body["confirmedStart"], "2026-12-25T23:00:00+09:00");
    assert_eq!(exec_body["confirmedEnd"], "2026-12-26T01:00:00+09:00");
    {
        let guard = provider.state.lock().expect("lock state");
        let last_fb = guard.freebusy_requests.last().expect("freebusy req");
        assert_eq!(last_fb["timeMin"], "2026-12-25T14:00:00Z");
        assert_eq!(last_fb["timeMax"], "2026-12-25T16:00:00Z");
    }

    let (_dst_action, exec_st, exec_body) = propose_approve_execute(
        h.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Disambiguated DST Event",
            "start": "2026-11-01T01:30:00-04:00",
            "end": "2026-11-01T02:30:00-05:00",
            "timeZone": "America/New_York",
            "sendInvites": false
        }),
    )
    .await;
    assert_eq!(exec_st, StatusCode::OK, "{exec_body}");
    assert_eq!(provider.creations(), 3);
    assert_eq!(provider.invites(), 0);

    h.shutdown().await;
}

#[tokio::test]
async fn conflict_changed_params_and_downgraded_scope_before_execute_create_zero_events() {
    let h = TestHarness::start("conflict-recheck").await;
    let provider = SyntheticGoogleCalendar::start("google-sub-pa14-3").await;
    provider.attach(&h.server);
    let (bot_id, conv_id) = seed_bot_and_conversation(&h).await;

    let (st, conn) =
        oauth_connect_calendar(h.port(), "gcal-pa14-conf", true, None, "write-code").await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    let conn_id = conn["connectionId"]
        .as_str()
        .expect("connectionId")
        .to_string();
    let (st, _) = grant_action(h.port(), &conn_id, &bot_id, &conv_id, true).await;
    assert_eq!(st, StatusCode::OK);

    let (st, prop) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Client Review",
                "start": "2026-12-26T10:00:00+09:00",
                "end": "2026-12-26T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["alice@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop}");
    let aid = prop["action"]["actionId"].as_str().unwrap().to_string();
    let (st, req_appr) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let old_binding = json!({
        "approvalId": req_appr["action"]["approvalId"],
        "canonicalPayloadSha256": req_appr["action"]["canonicalPayloadSha256"],
        "permissionVersion": req_appr["action"]["permissionVersion"],
        "effectId": req_appr["action"]["effectId"]
    });

    let (st, edited) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/actions/{aid}"),
        Some(json!({
            "payload": {
                "calendarId": "primary",
                "title": "Client Review",
                "start": "2026-12-26T10:00:00+09:00",
                "end": "2026-12-26T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["alice@example.test", "sneaky@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{edited}");
    assert_ne!(
        edited["action"]["canonicalPayloadSha256"],
        old_binding["canonicalPayloadSha256"]
    );
    let (st, stale_appr) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid}/approve"),
        Some(old_binding),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_appr}");
    assert_eq!(provider.creations(), 0);
    assert_eq!(provider.invites(), 0);

    let (st, prop2) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Conflict Race Meeting",
                "start": "2026-12-27T10:00:00+09:00",
                "end": "2026-12-27T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["bob@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop2}");
    let aid2 = prop2["action"]["actionId"].as_str().unwrap().to_string();
    let (st, req2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let binding2 = json!({
        "approvalId": req2["action"]["approvalId"],
        "canonicalPayloadSha256": req2["action"]["canonicalPayloadSha256"],
        "permissionVersion": req2["action"]["permissionVersion"],
        "effectId": req2["action"]["effectId"]
    });
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/approve"),
        Some(binding2.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    provider.set_busy(vec![("2026-12-27T01:30:00Z", "2026-12-27T02:30:00Z")]);
    let (st, conflict_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/execute"),
        Some(binding2.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{conflict_resp}");
    assert_eq!(
        conflict_resp["error"]["code"],
        "calendar_conflict_reconfirm_required"
    );
    assert_eq!(provider.creations(), 0);
    assert_eq!(provider.invites(), 0);

    let (st, replay_after_conflict) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/execute"),
        Some(binding2),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay_after_conflict}");
    assert_eq!(provider.creations(), 0);

    let (reconfirmed_action, reconf_st, reconf_body) = propose_approve_execute(
        h.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Conflict Race Meeting",
            "start": "2026-12-27T10:00:00+09:00",
            "end": "2026-12-27T11:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "allowConflicts": true,
            "attendees": ["bob@example.test"],
            "sendInvites": true
        }),
    )
    .await;
    assert_eq!(reconf_st, StatusCode::OK, "{reconf_body}");
    assert_eq!(reconfirmed_action["preview"]["allowConflicts"], true);
    assert_eq!(provider.creations(), 1);
    assert_eq!(provider.invites(), 1);

    provider.set_busy(vec![]);
    let (st, prop3) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Downgraded Token Test",
                "start": "2026-12-28T10:00:00+09:00",
                "end": "2026-12-28T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["carol@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop3}");
    let aid3 = prop3["action"]["actionId"].as_str().unwrap().to_string();
    let (st, req3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let binding3 = json!({
        "approvalId": req3["action"]["approvalId"],
        "canonicalPayloadSha256": req3["action"]["canonicalPayloadSha256"],
        "permissionVersion": req3["action"]["permissionVersion"],
        "effectId": req3["action"]["effectId"]
    });
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/approve"),
        Some(binding3.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    h.vault
        .set_secret(
            &format!("personal.{conn_id}"),
            &json!({
                "kind": "google_calendar",
                "subject": "google-sub-pa14-3",
                "client": "pa14-client",
                "secret": null,
                "access": "tok-downgraded-ro",
                "refresh": null,
                "expires": now_millis() + 3_600_000,
                "scopes": ["openid", READ_SCOPE],
                "remember": false
            })
            .to_string(),
            PersistenceMode::MemoryOnly,
        )
        .expect("downgrade secret");

    let (st, downgraded_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/execute"),
        Some(binding3),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{downgraded_exec}");
    assert_eq!(downgraded_exec["error"]["code"], "insufficient_scope");
    assert_eq!(provider.creations(), 1);
    assert_eq!(provider.invites(), 1);

    h.shutdown().await;
}

#[tokio::test]
async fn single_creation_dedup_response_loss_and_restart_reconcile_return_link_and_confirmed_time()
{
    let h1 = TestHarness::start("reconcile-restart").await;
    let provider = SyntheticGoogleCalendar::start("google-sub-pa14-4").await;
    provider.attach(&h1.server);
    let (bot_id, conv_id) = seed_bot_and_conversation(&h1).await;

    let (st, conn) =
        oauth_connect_calendar(h1.port(), "gcal-pa14-rec", true, None, "write-code").await;
    assert_eq!(st, StatusCode::OK, "{conn}");
    let conn_id = conn["connectionId"]
        .as_str()
        .expect("connectionId")
        .to_string();
    let (st, _) = grant_action(h1.port(), &conn_id, &bot_id, &conv_id, true).await;
    assert_eq!(st, StatusCode::OK);

    let (st, prop1) = owner_req(
        h1.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Secret Roadmap Sync",
                "description": "Confidential agenda item",
                "start": "2026-12-29T15:00:00+09:00",
                "end": "2026-12-29T16:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["alice@example.test", "bob@example.test"],
                "sendInvites": true,
                "reminderMinutes": 15
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop1}");
    let aid1 = prop1["action"]["actionId"].as_str().unwrap().to_string();
    let (st, req1) = owner_req(
        h1.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid1}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req1}");
    let action1 = req1["action"].clone();
    let binding1 = json!({
        "approvalId": action1["approvalId"],
        "canonicalPayloadSha256": action1["canonicalPayloadSha256"],
        "permissionVersion": action1["permissionVersion"],
        "effectId": action1["effectId"]
    });
    let (st, _) = owner_req(
        h1.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid1}/approve"),
        Some(binding1.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let exec_path1 = format!("/api/personal-connections/actions/{aid1}/execute");
    let ((st_a, body_a), (st_b, body_b)) = tokio::join!(
        owner_req(h1.port(), "POST", &exec_path1, Some(binding1.clone())),
        owner_req(h1.port(), "POST", &exec_path1, Some(binding1.clone())),
    );
    let (exec_body, conflict_st, conflict_body) = if st_a == StatusCode::OK {
        (body_a, st_b, body_b)
    } else {
        assert_eq!(st_b, StatusCode::OK, "a={st_a} {body_a} b={st_b} {body_b}");
        (body_b, st_a, body_a)
    };
    assert_eq!(conflict_st, StatusCode::CONFLICT, "{conflict_body}");
    assert!(
        matches!(
            conflict_body["error"]["code"].as_str(),
            Some("action_already_executed" | "action_already_claimed" | "action_not_executable")
        ),
        "{conflict_body}"
    );
    assert_eq!(exec_body["ok"], true);
    assert_eq!(exec_body["state"], "succeeded");
    assert_eq!(exec_body["externalRef"], "gcal-evt-1");
    assert_eq!(
        exec_body["externalLink"],
        "https://calendar.google.com/calendar/event?eid=gcal-evt-1"
    );
    assert_eq!(exec_body["confirmedStart"], "2026-12-29T15:00:00+09:00");
    assert_eq!(exec_body["confirmedEnd"], "2026-12-29T16:00:00+09:00");
    assert_eq!(provider.creations(), 1);
    assert_eq!(provider.invites(), 2);
    let ev1 = provider.last_event().expect("ev1");
    assert_eq!(ev1.effect_id, action1["effectId"].as_str().unwrap());
    assert_eq!(
        ev1.attendees,
        vec!["alice@example.test", "bob@example.test"]
    );
    assert_eq!(ev1.send_updates, "all");

    let (st, dup_exec) = owner_req(h1.port(), "POST", &exec_path1, Some(binding1)).await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup_exec}");
    assert_eq!(provider.creations(), 1);
    assert_eq!(provider.invites(), 2);

    let (st, bypass_succeeded) = owner_req(
        h1.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Secret Roadmap Sync",
                "description": "Confidential agenda item",
                "start": "2026-12-29T15:00:00+09:00",
                "end": "2026-12-29T16:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "allowConflicts": true,
                "attendees": ["alice@example.test", "bob@example.test"],
                "sendInvites": true,
                "reminderMinutes": 15
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bypass_succeeded}");
    assert_eq!(
        bypass_succeeded["error"]["code"],
        "effect_already_succeeded"
    );

    let (st, audit_resp) = owner_req(
        h1.port(),
        "GET",
        &format!(
            "/api/personal-connections/actions/{}/audit",
            action1["actionId"].as_str().unwrap()
        ),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{audit_resp}");
    let audit_text = audit_resp.to_string();
    assert!(!audit_text.contains("Secret Roadmap Sync"), "{audit_text}");
    assert!(
        !audit_text.contains("Confidential agenda item"),
        "{audit_text}"
    );
    assert!(!audit_text.contains("alice@example.test"), "{audit_text}");

    provider.set_mode(CreateMode::DropAfterWrite);
    let (action2, drop_st, drop_body) = propose_approve_execute(
        h1.port(),
        &conn_id,
        &bot_id,
        &conv_id,
        json!({
            "calendarId": "primary",
            "title": "Dropped Response Event",
            "start": "2026-12-30T10:00:00+09:00",
            "end": "2026-12-30T11:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "attendees": ["dave@example.test"],
            "sendInvites": true
        }),
    )
    .await;
    assert_eq!(drop_st, StatusCode::BAD_GATEWAY, "{drop_body}");
    assert_eq!(drop_body["state"], "outcome_uncertain");
    assert_eq!(drop_body["reconcileRequired"], true);
    assert_eq!(provider.creations(), 2);
    assert_eq!(provider.invites(), 3);

    let (root, vault) = h1.stop_keep_disk().await;
    let h2 = TestHarness::start_with_root(root, vault).await;
    provider.attach(&h2.server);
    provider.set_mode(CreateMode::Normal);

    let aid2 = action2["actionId"].as_str().unwrap();
    let (st, after_restart) = owner_req(
        h2.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid2}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_restart}");
    assert_eq!(after_restart["action"]["state"], "outcome_uncertain");
    assert_eq!(provider.creations(), 2);
    assert_eq!(provider.invites(), 3);

    let (st, bypass_uncertain) = owner_req(
        h2.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Dropped Response Event",
                "start": "2026-12-30T10:00:00+09:00",
                "end": "2026-12-30T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "allowConflicts": true,
                "attendees": ["dave@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bypass_uncertain}");
    assert_eq!(
        bypass_uncertain["error"]["code"],
        "effect_reconcile_required"
    );

    let (st, rec_resp) = owner_req(
        h2.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rec_resp}");
    assert_eq!(rec_resp["reconciled"], true);
    assert_eq!(rec_resp["state"], "succeeded");
    assert_eq!(rec_resp["externalRef"], "gcal-evt-2");
    assert_eq!(
        rec_resp["externalLink"],
        "https://calendar.google.com/calendar/event?eid=gcal-evt-2"
    );
    assert_eq!(rec_resp["confirmedStart"], "2026-12-30T10:00:00+09:00");
    assert_eq!(rec_resp["confirmedEnd"], "2026-12-30T11:00:00+09:00");
    assert_eq!(provider.creations(), 2);
    assert_eq!(provider.invites(), 3);
    assert_eq!(provider.lookup_count.load(Ordering::SeqCst), 1);

    let (st, prop3) = owner_req(
        h2.port(),
        "POST",
        "/api/personal-connections/actions/propose",
        Some(json!({
            "connectionId": conn_id,
            "botId": bot_id,
            "conversationId": conv_id,
            "actionKind": "calendar.create",
            "deviceScope": "local_only",
            "payload": {
                "calendarId": "primary",
                "title": "Crash In-Flight Event",
                "start": "2026-12-31T10:00:00+09:00",
                "end": "2026-12-31T11:00:00+09:00",
                "timeZone": "Asia/Seoul",
                "attendees": ["erin@example.test"],
                "sendInvites": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{prop3}");
    let aid3 = prop3["action"]["actionId"].as_str().unwrap().to_string();
    let (st, req3) = owner_req(
        h2.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/request-approval"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let binding3 = json!({
        "approvalId": req3["action"]["approvalId"],
        "canonicalPayloadSha256": req3["action"]["canonicalPayloadSha256"],
        "permissionVersion": req3["action"]["permissionVersion"],
        "effectId": req3["action"]["effectId"]
    });
    let (st, _) = owner_req(
        h2.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/approve"),
        Some(binding3.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (entered_rx, release_tx) = provider.arm_stall();
    provider.set_mode(CreateMode::StallAfterWrite);
    let port2 = h2.port();
    let aid3_bg = aid3.clone();
    let exec_task = tokio::spawn(async move {
        let _ = owner_req(
            port2,
            "POST",
            &format!("/api/personal-connections/actions/{aid3_bg}/execute"),
            Some(binding3),
        )
        .await;
    });
    tokio::time::timeout(std::time::Duration::from_secs(10), entered_rx)
        .await
        .expect("provider entered write")
        .expect("stall signal");
    assert_eq!(provider.creations(), 3);

    exec_task.abort();
    let (root2, vault2) = h2.stop_keep_disk().await;
    let _ = release_tx.send(());
    provider.set_mode(CreateMode::Normal);

    let h3 = TestHarness::start_with_root(root2, vault2).await;
    provider.attach(&h3.server);
    let (st, after_crash) = owner_req(
        h3.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid3}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{after_crash}");
    assert_eq!(after_crash["action"]["state"], "outcome_uncertain");
    assert_eq!(provider.creations(), 3);
    assert_eq!(provider.invites(), 4);

    let (st, rec3) = owner_req(
        h3.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{rec3}");
    assert_eq!(rec3["reconciled"], true);
    assert_eq!(rec3["state"], "succeeded");
    assert_eq!(rec3["externalRef"], "gcal-evt-3");
    assert_eq!(
        rec3["externalLink"],
        "https://calendar.google.com/calendar/event?eid=gcal-evt-3"
    );
    assert_eq!(rec3["confirmedStart"], "2026-12-31T10:00:00+09:00");
    assert_eq!(rec3["confirmedEnd"], "2026-12-31T11:00:00+09:00");
    assert_eq!(provider.creations(), 3);
    assert_eq!(provider.invites(), 4);
    assert_eq!(provider.lookup_count.load(Ordering::SeqCst), 2);

    h3.shutdown().await;
}
