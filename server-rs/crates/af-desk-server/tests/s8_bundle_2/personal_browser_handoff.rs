#![forbid(unsafe_code)]

use std::fs;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, UnavailableKeyStore};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;

const TOKEN: &str = "personal-browser-handoff-token-0123456789abcdef";
const ALPHA_COOKIE: &str = "COOKIE_ALPHA_SECRET_991";
const BETA_COOKIE: &str = "COOKIE_BETA_SECRET_882";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-personal-browser-handoff-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct ForeignOriginFixture {
    port: u16,
    hits: Arc<AtomicU64>,
    task: JoinHandle<()>,
}

impl ForeignOriginFixture {
    async fn start() -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind foreign origin");
        let port = listener.local_addr().expect("foreign addr").port();
        let hits = Arc::new(AtomicU64::new(0));
        let hits_bg = Arc::clone(&hits);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                hits_bg.fetch_add(1, Ordering::SeqCst);
                tokio::spawn(async move {
                    let mut buf = [0u8; 2048];
                    let _ = stream.read(&mut buf).await;
                    let body = "<!doctype html><html><body><p>foreign-origin</p></body></html>";
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self { port, hits, task }
    }
}

impl Drop for ForeignOriginFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

type SeenCookieLog = Arc<Mutex<Vec<(String, Option<String>)>>>;

struct AuthPortalFixture {
    port: u16,
    seen_cookies: SeenCookieLog,
    task: JoinHandle<()>,
}

fn parse_form_field(body: &str, key: &str) -> Option<String> {
    for pair in body.split('&') {
        let Some((k, v)) = pair.split_once('=') else {
            continue;
        };
        if k == key {
            return Some(v.replace('+', " "));
        }
    }
    None
}

fn extract_portal_cookie(raw_req: &str) -> Option<String> {
    for line in raw_req.lines() {
        let lower = line.to_ascii_lowercase();
        if let Some(rest) = lower.strip_prefix("cookie:") {
            let orig_val = &line[line.len() - rest.len()..];
            for part in orig_val.split(';') {
                let trimmed = part.trim();
                if let Some(v) = trimmed.strip_prefix("portal_sid=") {
                    return Some(v.trim().to_string());
                }
            }
        }
    }
    None
}

impl AuthPortalFixture {
    async fn start(foreign_port: u16) -> Self {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind auth portal");
        let port = listener.local_addr().expect("portal addr").port();
        let seen_cookies = Arc::new(Mutex::new(Vec::new()));
        let seen_bg = Arc::clone(&seen_cookies);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut stream, _)) = listener.accept().await else {
                    break;
                };
                let seen = Arc::clone(&seen_bg);
                tokio::spawn(async move {
                    let mut buf = vec![0u8; 8192];
                    let n = stream.read(&mut buf).await.unwrap_or(0);
                    let req = String::from_utf8_lossy(&buf[..n]).to_string();
                    let first_line = req.lines().next().unwrap_or("");
                    let mut parts = first_line.split_whitespace();
                    let method = parts.next().unwrap_or("GET");
                    let path = parts.next().unwrap_or("/");
                    let cookie = extract_portal_cookie(&req);
                    seen.lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((path.to_string(), cookie.clone()));

                    if method == "POST" && path == "/login" {
                        let body = req.split("\r\n\r\n").nth(1).unwrap_or("");
                        let user = parse_form_field(body, "username").unwrap_or_default();
                        let pass = parse_form_field(body, "password").unwrap_or_default();
                        if user == "acct-mfa" {
                            let resp = "HTTP/1.1 302 Found\r\nLocation: /mfa\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.shutdown().await;
                            return;
                        }
                        if user == "acct-cross-origin" {
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nLocation: http://127.0.0.1:{foreign_port}/escape\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.shutdown().await;
                            return;
                        }
                        if user == "acct-alpha" && pass == "alpha-pass-1" {
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nSet-Cookie: portal_sid={ALPHA_COOKIE}; Path=/; Max-Age=3600; HttpOnly; SameSite=Lax\r\nLocation: /portal/items\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.shutdown().await;
                            return;
                        }
                        if user == "acct-beta" && pass == "beta-pass-2" {
                            let resp = format!(
                                "HTTP/1.1 302 Found\r\nSet-Cookie: portal_sid={BETA_COOKIE}; Path=/; Max-Age=3600; HttpOnly; SameSite=Lax\r\nLocation: /portal/items\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(resp.as_bytes()).await;
                            let _ = stream.shutdown().await;
                            return;
                        }
                        let resp = "HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }

                    if path == "/login" {
                        let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Sign in to your account</title></head><body>
<h1>Sign in to your account</h1>
<form method="POST" action="/login">
  <input id="username" name="username" type="text" />
  <input id="password" name="password" type="password" autocomplete="current-password" />
  <button id="submit-btn" type="submit">Sign In</button>
</form>
</body></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }

                    if path == "/mfa" || path == "/portal/mfa-challenge" {
                        let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Two-factor authentication</title></head><body>
<h1>Two-factor authentication</h1>
<form><input id="otp" type="text" autocomplete="one-time-code" /></form>
</body></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }

                    if path == "/portal/switched-account" {
                        let html = r#"<!doctype html><html><head><meta charset="utf-8"><title>Portal Items</title></head><body>
<span id="active-account" data-account-id="acct-beta">acct-beta</span>
<main id="portal">
  <div class="item"><h2 class="title">Beta Private Record</h2><span class="status">Shipped</span></div>
</main>
</body></html>"#;
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }

                    if path == "/portal/items" {
                        let html = match cookie.as_deref() {
                            Some(ALPHA_COOKIE) => {
                                r#"<!doctype html><html><head><meta charset="utf-8"><title>Portal Items</title></head><body>
<span id="active-account" data-account-id="acct-alpha">acct-alpha</span>
<main id="portal">
  <div class="item"><h2 class="title">Alpha Private Schedule</h2><span class="status">Confirmed</span></div>
</main>
</body></html>"#
                            }
                            Some(BETA_COOKIE) => {
                                r#"<!doctype html><html><head><meta charset="utf-8"><title>Portal Items</title></head><body>
<span id="active-account" data-account-id="acct-beta">acct-beta</span>
<main id="portal">
  <div class="item"><h2 class="title">Beta Private Receipt</h2><span class="status">Completed</span></div>
</main>
</body></html>"#
                            }
                            _ => {
                                let resp = "HTTP/1.1 302 Found\r\nLocation: /login\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                                let _ = stream.write_all(resp.as_bytes()).await;
                                let _ = stream.shutdown().await;
                                return;
                            }
                        };
                        let resp = format!(
                            "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                            html.len()
                        );
                        let _ = stream.write_all(resp.as_bytes()).await;
                        let _ = stream.shutdown().await;
                        return;
                    }

                    let body = "<!doctype html><html><body>not found</body></html>";
                    let resp = format!(
                        "HTTP/1.1 404 Not Found\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    let _ = stream.write_all(resp.as_bytes()).await;
                    let _ = stream.shutdown().await;
                });
            }
        });
        Self {
            port,
            seen_cookies,
            task,
        }
    }

    fn origin(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    fn url(&self, path: &str) -> String {
        format!("http://127.0.0.1:{}{path}", self.port)
    }

    fn take_seen_cookies(&self) -> Vec<(String, Option<String>)> {
        std::mem::take(&mut *self.seen_cookies.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Drop for AuthPortalFixture {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    server: RunningServer,
    cleanup_root: bool,
}

impl Harness {
    async fn start_at(root: PathBuf, label: &str, cleanup_root: bool) -> Self {
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        let fake_home = root.join("home");
        let fake_bin = root.join("bin");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&lock_dir).expect("lock dir");
        fs::create_dir_all(&fake_home).expect("home dir");
        fs::create_dir_all(&fake_bin).expect("bin dir");
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle"),
            ),
            version: "0.0.0-pa12".to_string(),
            instance_id: format!("pa12-{label}"),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server = spawn_server_with_isolated_discovery(cfg, fake_home, fake_bin, true)
            .await
            .expect("spawn server");
        Self {
            root,
            data_dir,
            server,
            cleanup_root,
        }
    }

    async fn start(label: &str) -> Self {
        Self::start_at(temp_dir(label), label, true).await
    }

    async fn req_with_token(
        &self,
        method: Method,
        path: &str,
        token: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.server.port()))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let raw_body = body.map(|v| v.to_string()).unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.server.port()))
            .header("authorization", format!("Bearer {token}"));
        if !raw_body.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(bytes::Bytes::from(raw_body)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, json)
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.req_with_token(method, path, TOKEN, body).await
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        if self.cleanup_root {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn portal_site_policy(
    origin: &str,
    allow_retention: bool,
    max_ttl_secs: u64,
    handoff_timeout_secs: u64,
    remote_logout_path: Option<&str>,
) -> Value {
    json!({
        "siteId": "portal-site",
        "origin": origin,
        "allowedPathPatterns": ["/portal/items", "/portal/mfa-challenge", "/portal/switched-account"],
        "allowedReadActions": ["list"],
        "automationAllowed": true,
        "rateLimit": { "maxCalls": 100, "windowSecs": 60 },
        "extractedFieldSchema": {
            "containerSelector": "#portal",
            "itemSelector": ".item",
            "emptyStateSelector": ".empty-state",
            "maxItems": 20,
            "fields": [
                { "name": "title", "selector": ".title", "required": true, "maxLen": 120 },
                { "name": "status", "selector": ".status", "required": true, "maxLen": 64 }
            ]
        },
        "handoff": {
            "enabled": true,
            "accountIdentitySelector": "#active-account",
            "loginPathPatterns": ["/login", "/mfa"],
            "allowSessionRetention": allow_retention,
            "maxSessionTtlSecs": max_ttl_secs,
            "handoffTimeoutSecs": handoff_timeout_secs,
            "remoteLogoutPath": remote_logout_path
        }
    })
}

fn configure_bot(data_dir: &Path, bot_id: &str, sites: Value, grant_interact: bool) {
    let db = DeskDb::open(&data_dir.join("agentflow.db"), None).expect("open db");
    let _ = db.personal_install_owner(true).expect("install owner");
    db.create_bot(&json!({
        "botId": bot_id,
        "slug": bot_id,
        "displayName": format!("PA12 Bot {bot_id}"),
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("create bot");
    let read_scope = json!({
        "enabled": true,
        "publicSites": sites,
    });
    db.upsert_bot_capability(bot_id, "browser.read", &read_scope)
        .expect("grant browser.read");
    if grant_interact {
        db.upsert_bot_capability(
            bot_id,
            "browser.interact",
            &json!({ "enabled": true, "allowInteract": true }),
        )
        .expect("grant browser.interact");
    }
}

async fn owner_type_field(
    harness: &Harness,
    handoff_id: &str,
    lease: &str,
    selector: &str,
    text: &str,
) {
    let (st, body) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/input",
            Some(json!({
                "handoffId": handoff_id,
                "controlLeaseToken": lease,
                "input": { "type": "selector.click", "selector": selector },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "focus {selector} failed: {body}");

    let (st, body) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/input",
            Some(json!({
                "handoffId": handoff_id,
                "controlLeaseToken": lease,
                "input": { "type": "text.insert", "text": text },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "insert into {selector} failed: {body}");
}

struct OwnerLoginSpec<'a> {
    bot_id: &'a str,
    account_id: &'a str,
    username: &'a str,
    password: &'a str,
    persistence_mode: &'a str,
    ttl_secs: Option<u64>,
}

async fn perform_owner_login(
    harness: &Harness,
    portal: &AuthPortalFixture,
    spec: OwnerLoginSpec<'_>,
) -> Value {
    let mut start_body = json!({
        "botId": spec.bot_id,
        "siteId": "portal-site",
        "accountId": spec.account_id,
        "url": portal.url("/portal/items"),
        "persistenceMode": spec.persistence_mode,
    });
    if let Some(ttl) = spec.ttl_secs {
        start_body["ttlSecs"] = json!(ttl);
    }
    let (status, started) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(start_body),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "start failed ({}, {}): {started}",
        spec.bot_id,
        spec.account_id
    );
    assert_eq!(started["state"], "handoff_pending");
    assert_eq!(started["accountId"], spec.account_id);
    assert_eq!(started["origin"], portal.origin());
    let handoff_id = started["handoffId"]
        .as_str()
        .expect("handoffId")
        .to_string();

    let (status, claimed) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({
                "handoffId": handoff_id,
                "loginUrl": portal.url("/login"),
            })),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::OK,
        "claim failed ({}, {}): {claimed}",
        spec.bot_id,
        spec.account_id
    );
    assert_eq!(claimed["state"], "owner_exclusive_control");
    let lease = claimed["controlLeaseToken"]
        .as_str()
        .expect("controlLeaseToken")
        .to_string();

    owner_type_field(harness, &handoff_id, &lease, "#username", spec.username).await;
    owner_type_field(harness, &handoff_id, &lease, "#password", spec.password).await;

    let (st, _) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/input",
            Some(json!({
                "handoffId": handoff_id,
                "controlLeaseToken": lease,
                "input": { "type": "selector.click", "selector": "#submit-btn" },
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "submit failed ({}, {})",
        spec.bot_id,
        spec.account_id
    );

    let (st, completed) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/complete",
            Some(json!({
                "handoffId": handoff_id,
                "controlLeaseToken": lease,
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "complete failed ({}, {}): {completed}",
        spec.bot_id,
        spec.account_id
    );
    completed
}

#[tokio::test]
async fn capability_fail_closed_and_state_machine_guards() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let harness = Harness::start("state-machine").await;
    harness.server.allow_test_bot_fixture_port(portal.port);
    harness.server.allow_test_bot_fixture_port(foreign.port);

    let (st, snap) = harness.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.web_handoff"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["personal_assist.web_handoff"]["reason"],
        "disabled"
    );

    let (st, body) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(body["error"]["code"], "capability_unavailable");
    assert_eq!(body["error"]["capability"], "personal_assist.web_handoff");

    let (st, _) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/unknown",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let (st, _) = harness
        .req(Method::GET, "/api/personal-connections/handoff/start", None)
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    let public_only = json!([{
        "siteId": "public-only",
        "origin": portal.origin(),
        "allowedPathPatterns": ["/portal/items"],
        "allowedReadActions": ["list"],
        "automationAllowed": true,
        "rateLimit": { "maxCalls": 10, "windowSecs": 60 },
        "extractedFieldSchema": {
            "containerSelector": "#portal",
            "itemSelector": ".item",
            "emptyStateSelector": ".empty-state",
            "maxItems": 10,
            "fields": [{ "name": "title", "selector": ".title", "required": true, "maxLen": 80 }]
        }
    }]);
    configure_bot(&harness.data_dir, "bot-public-only", public_only, false);

    let (st, snap2) = harness.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap2["capabilities"]["items"]["personal_assist.web_read"]["state"],
        "available"
    );
    assert_eq!(
        snap2["capabilities"]["items"]["personal_assist.web_handoff"]["state"],
        "unavailable"
    );

    configure_bot(
        &harness.data_dir,
        "bot-main",
        json!([portal_site_policy(&portal.origin(), true, 300, 120, None)]),
        true,
    );

    let (st, snap3) = harness.req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap3["capabilities"]["items"]["personal_assist.web_handoff"]["state"],
        "available"
    );

    let (st, started) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-main",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{started}");
    assert_eq!(started["persistenceMode"], "ephemeral");
    assert_eq!(
        started["stateTrace"],
        json!(["bot_stopped", "handoff_pending"])
    );
    let hid = started["handoffId"].as_str().expect("hid").to_string();

    let (st, raw_resume) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/complete",
            Some(json!({
                "handoffId": hid,
                "controlLeaseToken": "fabricated-lease",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(raw_resume["error"]["code"], "handoff_invalid_state");
    assert_eq!(raw_resume["autoResumed"], false);

    let (st, claimed) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({
                "handoffId": hid,
                "loginUrl": portal.url("/login"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{claimed}");
    assert_eq!(claimed["state"], "owner_exclusive_control");
    let lease = claimed["controlLeaseToken"]
        .as_str()
        .expect("lease")
        .to_string();

    let (st, second_claim) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({ "handoffId": hid })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        second_claim["error"]["code"],
        "concurrent_control_forbidden"
    );

    for bot_tool in [
        json!({ "tool": "browser_snapshot" }),
        json!({ "tool": "browser_screenshot" }),
        json!({ "tool": "browser_extract", "mode": "text" }),
        json!({ "tool": "browser_click", "selector": "#submit-btn" }),
        json!({ "tool": "browser_type", "selector": "#password", "text": "bot-injected" }),
    ] {
        let (st, err) = harness
            .req(
                Method::POST,
                "/api/bots/bot-main/browser/action",
                Some(bot_tool),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{err}");
        assert_eq!(err["error"]["code"], "handoff_active");
    }

    let (st, bot_state) = harness
        .req(Method::GET, "/api/bots/bot-main/browser/state", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(bot_state["handoffActive"], true);
    assert_eq!(bot_state["url"], "");
    assert_eq!(bot_state["origin"], "");
    assert!(bot_state["latestArtifactId"].is_null());

    let (st, pub_err) = harness
        .req(
            Method::POST,
            "/api/personal-connections/web",
            Some(json!({
                "botId": "bot-main",
                "siteId": "portal-site",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(pub_err["error"]["code"], "handoff_active");

    for forbidden in [
        "credential_fill",
        "vault_fill",
        "extract_cookies",
        "get_cookies",
    ] {
        let (st, err) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/input",
                Some(json!({
                    "handoffId": hid,
                    "controlLeaseToken": lease,
                    "input": { "type": forbidden },
                })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{forbidden}: {err}");
    }

    let (st, premature) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/complete",
            Some(json!({
                "handoffId": hid,
                "controlLeaseToken": lease,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{premature}");
    assert_eq!(premature["error"]["code"], "auth_screen_still_open");
    assert_eq!(premature["autoResumed"], false);
    assert_eq!(premature["leaseInvalidated"], true);

    let (st, stale_input) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/input",
            Some(json!({
                "handoffId": hid,
                "controlLeaseToken": lease,
                "input": { "type": "key.char", "text": "x" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_input["error"]["code"], "invalid_control_lease");

    let completed = perform_owner_login(
        &harness,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-main",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "ephemeral",
            ttl_secs: None,
        },
    )
    .await;
    assert_eq!(completed["state"], "read_resumed");
    assert_eq!(
        completed["stateTrace"],
        json!([
            "bot_stopped",
            "handoff_pending",
            "owner_exclusive_control",
            "auth_screen_closed_verified",
            "origin_and_account_reverified",
            "read_resumed"
        ])
    );
    assert_eq!(completed["audit"]["screenshotsRecorded"], 0);
    assert_eq!(completed["audit"]["modelTransmissions"], 0);
    assert_eq!(completed["leaseInvalidated"], true);

    let session_id = completed["webSessionId"].as_str().expect("webSessionId");
    let (st, read_ok) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": session_id,
                "botId": "bot-main",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{read_ok}");
    assert_eq!(read_ok["items"][0]["title"], "Alpha Private Schedule");

    let (st, ended) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/end-task",
            Some(json!({ "webSessionId": session_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ended}");
    assert_eq!(ended["discarded"], true);

    let (st, after_end) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": session_id,
                "botId": "bot-main",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(after_end["error"]["code"], "session_expired");
    assert_eq!(after_end["requiresFreshLogin"], true);

    let (st, wrong_acct_start) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-main",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let hid2 = wrong_acct_start["handoffId"].as_str().unwrap().to_string();
    let (st, claim2) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({ "handoffId": hid2, "loginUrl": portal.url("/login") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let lease2 = claim2["controlLeaseToken"].as_str().unwrap().to_string();
    owner_type_field(&harness, &hid2, &lease2, "#username", "acct-beta").await;
    owner_type_field(&harness, &hid2, &lease2, "#password", "beta-pass-2").await;
    let _ = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/input",
            Some(json!({
                "handoffId": hid2,
                "controlLeaseToken": lease2,
                "input": { "type": "selector.click", "selector": "#submit-btn" },
            })),
        )
        .await;
    let (st, mismatch) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/complete",
            Some(json!({ "handoffId": hid2, "controlLeaseToken": lease2 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{mismatch}");
    assert_eq!(mismatch["error"]["code"], "account_mismatch");
    assert_eq!(mismatch["autoResumed"], false);
    assert_eq!(mismatch["leaseInvalidated"], true);

    harness.shutdown().await;
}

#[tokio::test]
async fn strict_isolation_between_two_accounts_on_one_bot_and_two_bots_on_one_account() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let harness = Harness::start("isolation").await;
    harness.server.allow_test_bot_fixture_port(portal.port);
    harness.server.allow_test_bot_fixture_port(foreign.port);

    let sites = json!([portal_site_policy(&portal.origin(), false, 300, 120, None)]);
    configure_bot(&harness.data_dir, "bot-one", sites.clone(), false);
    configure_bot(&harness.data_dir, "bot-two", sites, false);

    let comp_a = perform_owner_login(
        &harness,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-one",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "ephemeral",
            ttl_secs: None,
        },
    )
    .await;
    let sess_a = comp_a["webSessionId"].as_str().unwrap().to_string();

    let (comp_b, comp_bot2) = tokio::join!(
        perform_owner_login(
            &harness,
            &portal,
            OwnerLoginSpec {
                bot_id: "bot-one",
                account_id: "acct-beta",
                username: "acct-beta",
                password: "beta-pass-2",
                persistence_mode: "ephemeral",
                ttl_secs: None,
            },
        ),
        perform_owner_login(
            &harness,
            &portal,
            OwnerLoginSpec {
                bot_id: "bot-two",
                account_id: "acct-alpha",
                username: "acct-alpha",
                password: "alpha-pass-1",
                persistence_mode: "ephemeral",
                ttl_secs: None,
            },
        ),
    );
    let sess_b = comp_b["webSessionId"].as_str().unwrap().to_string();
    let sess_bot2 = comp_bot2["webSessionId"].as_str().unwrap().to_string();

    portal.take_seen_cookies();

    let (st, read_a) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_a,
                "botId": "bot-one",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
                "includeScreenshot": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{read_a}");
    assert_eq!(read_a["items"][0]["title"], "Alpha Private Schedule");
    assert_eq!(read_a["screenshot"]["sessionIsolated"], true);
    let shot_a = read_a["screenshot"]["artifactId"]
        .as_str()
        .expect("shot_a")
        .to_string();
    let cookies_a = portal.take_seen_cookies();
    assert!(
        cookies_a
            .iter()
            .any(|(_, c)| c.as_deref() == Some(ALPHA_COOKIE))
    );
    assert!(
        !cookies_a
            .iter()
            .any(|(_, c)| c.as_deref() == Some(BETA_COOKIE))
    );

    let (st, read_b) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_b,
                "botId": "bot-one",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "action": "list",
                "url": portal.url("/portal/items"),
                "includeScreenshot": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{read_b}");
    assert_eq!(read_b["items"][0]["title"], "Beta Private Receipt");
    let cookies_b = portal.take_seen_cookies();
    assert!(
        cookies_b
            .iter()
            .any(|(_, c)| c.as_deref() == Some(BETA_COOKIE))
    );
    assert!(
        !cookies_b
            .iter()
            .any(|(_, c)| c.as_deref() == Some(ALPHA_COOKIE))
    );

    let (st, cross_acct) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_a,
                "botId": "bot-one",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(cross_acct["error"]["code"], "session_account_mismatch");

    let (st, cross_bot) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_a,
                "botId": "bot-two",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(cross_bot["error"]["code"], "session_bot_mismatch");

    let (st, bot_shot_leak) = harness
        .req(
            Method::GET,
            &format!("/api/bots/bot-two/browser/screenshots/{shot_a}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{bot_shot_leak}");

    assert_ne!(sess_bot2, sess_a);

    let (st, _) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/logout",
            Some(json!({ "webSessionId": sess_a })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bot1_after) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_a,
                "botId": "bot-one",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(bot1_after["error"]["code"], "session_revoked");

    let (st, bot2_still_ok) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_bot2,
                "botId": "bot-two",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{bot2_still_ok}");
    assert_eq!(bot2_still_ok["items"][0]["title"], "Alpha Private Schedule");

    harness.shutdown().await;
}

#[tokio::test]
async fn mfa_cancel_disconnect_timeout_and_origin_escape_invalidate_leases_without_auto_resume() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let harness = Harness::start("failures").await;
    harness.server.allow_test_bot_fixture_port(portal.port);
    harness.server.allow_test_bot_fixture_port(foreign.port);

    configure_bot(
        &harness.data_dir,
        "bot-fail",
        json!([portal_site_policy(&portal.origin(), false, 60, 1, None)]),
        false,
    );
    configure_bot(
        &harness.data_dir,
        "bot-fail-2",
        json!([portal_site_policy(&portal.origin(), false, 60, 120, None)]),
        false,
    );

    let (st, s_timeout) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-fail",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "timeout start: {s_timeout}");
    let hid_t = s_timeout["handoffId"].as_str().unwrap().to_string();
    let (st, c_timeout) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({ "handoffId": hid_t, "loginUrl": portal.url("/login") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "timeout claim: {c_timeout}");
    let lease_t = c_timeout["controlLeaseToken"].as_str().unwrap().to_string();
    let timeout_deadline = tokio::time::Instant::now() + Duration::from_millis(1300);

    let timeout_fut = async {
        tokio::time::sleep_until(timeout_deadline).await;
        let (st, timed_out) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/complete",
                Some(json!({ "handoffId": hid_t, "controlLeaseToken": lease_t })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "timeout complete: {timed_out}");
        assert_eq!(timed_out["error"]["code"], "invalid_control_lease");
        assert_eq!(timed_out["autoResumed"], false);

        let (st, restarted_after_watchdog) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/start",
                Some(json!({
                    "botId": "bot-fail",
                    "siteId": "portal-site",
                    "accountId": "acct-alpha",
                    "url": portal.url("/portal/items"),
                })),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "watchdog must auto-release bot lock after timeout: {restarted_after_watchdog}"
        );
        let hid_t2 = restarted_after_watchdog["handoffId"]
            .as_str()
            .unwrap()
            .to_string();
        let (st, _) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/cancel",
                Some(json!({ "handoffId": hid_t2 })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "timeout cancel hid_t2");
    };

    let mfa_and_origin_fut = async {
        let (st, s_mfa) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/start",
                Some(json!({
                    "botId": "bot-fail-2",
                    "siteId": "portal-site",
                    "accountId": "acct-mfa",
                    "url": portal.url("/portal/items"),
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "mfa start: {s_mfa}");
        let hid_mfa = s_mfa["handoffId"].as_str().unwrap().to_string();
        let (st, c_mfa) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/claim",
                Some(json!({ "handoffId": hid_mfa, "loginUrl": portal.url("/login") })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "mfa claim: {c_mfa}");
        let lease_mfa = c_mfa["controlLeaseToken"].as_str().unwrap().to_string();
        owner_type_field(&harness, &hid_mfa, &lease_mfa, "#username", "acct-mfa").await;
        let _ = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/input",
                Some(json!({
                    "handoffId": hid_mfa,
                    "controlLeaseToken": lease_mfa,
                    "input": { "type": "selector.click", "selector": "#submit-btn" },
                })),
            )
            .await;
        let (st, mfa_resp) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/complete",
                Some(json!({ "handoffId": hid_mfa, "controlLeaseToken": lease_mfa })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "mfa complete: {mfa_resp}");
        assert_eq!(mfa_resp["error"]["code"], "mfa_required");
        assert_eq!(mfa_resp["autoResumed"], false);
        assert_eq!(mfa_resp["leaseInvalidated"], true);

        let (st, old_lease_mfa) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/input",
                Some(json!({
                    "handoffId": hid_mfa,
                    "controlLeaseToken": lease_mfa,
                    "input": { "type": "key.char", "text": "1" },
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "mfa stale input: {old_lease_mfa}");
        assert_eq!(old_lease_mfa["error"]["code"], "invalid_control_lease");

        let (st, s_origin) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/start",
                Some(json!({
                    "botId": "bot-fail-2",
                    "siteId": "portal-site",
                    "accountId": "acct-cross-origin",
                    "url": portal.url("/portal/items"),
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "origin start: {s_origin}");
        let hid_o = s_origin["handoffId"].as_str().unwrap().to_string();
        let (st, c_origin) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/claim",
                Some(json!({ "handoffId": hid_o, "loginUrl": portal.url("/login") })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "origin claim: {c_origin}");
        let lease_o = c_origin["controlLeaseToken"].as_str().unwrap().to_string();
        owner_type_field(&harness, &hid_o, &lease_o, "#username", "acct-cross-origin").await;
        let (st, escaped) = harness
            .req(
                Method::POST,
                "/api/personal-connections/handoff/input",
                Some(json!({
                    "handoffId": hid_o,
                    "controlLeaseToken": lease_o,
                    "input": { "type": "selector.click", "selector": "#submit-btn" },
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "origin submit: {escaped}");
        assert_eq!(escaped["error"]["code"], "origin_mismatch");
        assert_eq!(escaped["autoResumed"], false);
        assert_eq!(escaped["leaseInvalidated"], true);
        assert!(foreign.hits.load(Ordering::SeqCst) >= 1, "origin hit count");
    };

    tokio::join!(timeout_fut, mfa_and_origin_fut);

    let (st, s_cancel) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-fail-2",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "cancel start: {s_cancel}");
    let hid_c = s_cancel["handoffId"].as_str().unwrap().to_string();
    let (st, c_cancel) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/claim",
            Some(json!({ "handoffId": hid_c, "loginUrl": portal.url("/login") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "cancel claim: {c_cancel}");
    let lease_c = c_cancel["controlLeaseToken"].as_str().unwrap().to_string();

    let (st, cancelled) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/cancel",
            Some(json!({ "handoffId": hid_c, "reason": "disconnect" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "cancel: {cancelled}");
    assert_eq!(cancelled["state"], "disconnected");
    assert_eq!(cancelled["autoResumed"], false);
    assert_eq!(cancelled["leaseInvalidated"], true);

    let (st, reuse_after_cancel) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/complete",
            Some(json!({ "handoffId": hid_c, "controlLeaseToken": lease_c })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "cancel stale complete: {reuse_after_cancel}"
    );
    assert_eq!(reuse_after_cancel["error"]["code"], "invalid_control_lease");

    harness.shutdown().await;
}

#[tokio::test]
async fn retention_protection_restart_expiry_logout_revocation_and_keystore_failure() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let root = temp_dir("retention");
    let shared_keystore = Arc::new(InMemoryKeyStore::new());

    let h1 = Harness::start_at(root.clone(), "boot1", false).await;
    h1.server.allow_test_bot_fixture_port(portal.port);
    h1.server
        .set_test_web_session_keystore(Arc::new(UnavailableKeyStore));

    configure_bot(
        &h1.data_dir,
        "bot-ret",
        json!([portal_site_policy(
            &portal.origin(),
            true,
            120,
            120,
            Some("/logout")
        )]),
        false,
    );

    let (st, refused) = h1
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
                "persistenceMode": "retain",
                "ttlSecs": 60,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{refused}");
    assert_eq!(refused["error"]["code"], "protected_storage_unavailable");
    assert_eq!(refused["requiresFreshLogin"], true);
    assert_eq!(refused["retentionRefused"], true);
    assert!(!h1.data_dir.join("personal-web-sessions").exists());

    h1.server.set_test_web_session_keystore(
        Arc::clone(&shared_keystore) as Arc<dyn af_desk_server::vault::MasterKeyStore>
    );

    let short_ttl = perform_owner_login(
        &h1,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-ret",
            account_id: "acct-beta",
            username: "acct-beta",
            password: "beta-pass-2",
            persistence_mode: "retain",
            ttl_secs: Some(1),
        },
    )
    .await;
    let short_id = short_ttl["webSessionId"].as_str().unwrap().to_string();
    let short_blob = h1
        .data_dir
        .join("personal-web-sessions")
        .join(format!("{short_id}.vault"));
    assert!(short_blob.exists());
    let short_expires_at = tokio::time::Instant::now() + Duration::from_millis(1200);

    let eph = perform_owner_login(
        &h1,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-ret",
            account_id: "acct-beta",
            username: "acct-beta",
            password: "beta-pass-2",
            persistence_mode: "ephemeral",
            ttl_secs: None,
        },
    )
    .await;
    let eph_id = eph["webSessionId"].as_str().unwrap().to_string();
    let (st, eph_shot_read) = h1
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": eph_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "action": "list",
                "url": portal.url("/portal/items"),
                "includeScreenshot": true,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{eph_shot_read}");
    let eph_shot_dir = h1
        .data_dir
        .join("bot-browser-artifacts")
        .join("web-sessions")
        .join(&eph_id);
    assert!(
        eph_shot_dir.exists(),
        "ephemeral screenshot dir should exist before restart"
    );

    let retained = perform_owner_login(
        &h1,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-ret",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "retain",
            ttl_secs: Some(60),
        },
    )
    .await;
    let retained_id = retained["webSessionId"].as_str().unwrap().to_string();
    assert_eq!(retained["persistenceMode"], "retain");

    let vault_blob = h1
        .data_dir
        .join("personal-web-sessions")
        .join(format!("{retained_id}.vault"));
    assert!(vault_blob.exists(), "encrypted session blob must exist");
    let blob_text = fs::read_to_string(&vault_blob).expect("read encrypted blob");
    assert!(!blob_text.contains(ALPHA_COOKIE));
    assert!(!blob_text.contains("alpha-pass-1"));

    tokio::time::sleep_until(short_expires_at).await;

    h1.shutdown().await;

    let h2 = Harness::start_at(root.clone(), "boot2-nokey", false).await;
    h2.server.allow_test_bot_fixture_port(portal.port);
    h2.server
        .set_test_web_session_keystore(Arc::new(UnavailableKeyStore));

    assert!(
        !eph_shot_dir.exists(),
        "ephemeral screenshot dir must be cleaned on boot before any read"
    );
    assert!(
        !short_blob.exists(),
        "expired retain blob must be cleaned on boot before any read"
    );

    let (st, eph_after_restart) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": eph_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{eph_after_restart}");
    assert_eq!(eph_after_restart["error"]["code"], "session_expired");
    assert_eq!(eph_after_restart["requiresFreshLogin"], true);

    let (st, keystore_fail) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": retained_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{keystore_fail}");
    assert_eq!(
        keystore_fail["error"]["code"],
        "protected_storage_unavailable"
    );
    assert_eq!(keystore_fail["requiresFreshLogin"], true);

    h2.server.set_test_web_session_keystore(
        Arc::clone(&shared_keystore) as Arc<dyn af_desk_server::vault::MasterKeyStore>
    );

    let (st, restored_ok) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": retained_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored_ok}");
    assert_eq!(restored_ok["items"][0]["title"], "Alpha Private Schedule");

    let (st, mfa_during_read) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": retained_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/mfa-challenge"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{mfa_during_read}");
    assert_eq!(mfa_during_read["error"]["code"], "mfa_required");
    assert_eq!(mfa_during_read["requiresFreshLogin"], true);
    assert_eq!(mfa_during_read["autoResumed"], false);
    assert!(!vault_blob.exists(), "MFA invalidation wipes retained blob");

    let (st, expired_read) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": short_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{expired_read}");
    assert_eq!(expired_read["error"]["code"], "session_expired");
    assert_eq!(expired_read["requiresFreshLogin"], true);
    assert!(
        !h2.data_dir
            .join("personal-web-sessions")
            .join(format!("{short_id}.vault"))
            .exists()
    );

    let retained2 = perform_owner_login(
        &h2,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-ret",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "retain",
            ttl_secs: Some(60),
        },
    )
    .await;
    let retained2_id = retained2["webSessionId"].as_str().unwrap().to_string();

    let (st, logout_resp) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/logout",
            Some(json!({
                "webSessionId": retained2_id,
                "attemptRemoteLogout": false,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{logout_resp}");
    assert_eq!(logout_resp["localSessionWiped"], true);
    assert_eq!(logout_resp["profileDeleted"], true);
    assert_eq!(logout_resp["remoteLogoutSupported"], true);
    assert_eq!(logout_resp["remoteLoggedOut"], false);
    assert!(
        !h2.data_dir
            .join("personal-web-sessions")
            .join(format!("{retained2_id}.vault"))
            .exists()
    );

    let (st, after_logout) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": retained2_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(after_logout["error"]["code"], "session_revoked");

    let retained3 = perform_owner_login(
        &h2,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-ret",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "retain",
            ttl_secs: Some(60),
        },
    )
    .await;
    let retained3_id = retained3["webSessionId"].as_str().unwrap().to_string();

    let (st, revoked) = h2
        .req(
            Method::DELETE,
            &format!("/api/personal-connections/revoke/{retained3_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{revoked}");
    assert_eq!(revoked["revoked"], true);
    assert_eq!(revoked["localSessionWiped"], true);
    assert_eq!(revoked["remoteLoggedOut"], false);
    assert!(
        !h2.data_dir
            .join("personal-web-sessions")
            .join(format!("{retained3_id}.vault"))
            .exists()
    );

    let (st, revoked_again) = h2
        .req(
            Method::DELETE,
            &format!("/api/personal-connections/revoke/{retained3_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{revoked_again}");
    assert_eq!(revoked_again["revoked"], true);

    let (st, end_after_revoke) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/end-task",
            Some(json!({ "webSessionId": retained3_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{end_after_revoke}");

    let (st, status_still_revoked) = h2
        .req(
            Method::GET,
            &format!("/api/personal-connections/handoff/sessions/{retained3_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{status_still_revoked}");
    assert_eq!(status_still_revoked["status"], "revoked");

    let (st, after_revoke) = h2
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": retained3_id,
                "botId": "bot-ret",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(after_revoke["error"]["code"], "session_revoked");

    h2.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn mobile_denied_missing_browser_and_runtime_account_switch() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let harness = Harness::start("mobile-and-switch").await;
    harness.server.allow_test_bot_fixture_port(portal.port);

    configure_bot(
        &harness.data_dir,
        "bot-mob",
        json!([portal_site_policy(&portal.origin(), false, 60, 120, None)]),
        false,
    );

    let (st, issued) = harness
        .req(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": "mobile:standard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{issued}");
    let (st, exchanged) = harness
        .req(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": format!("dev-{}", uuid::Uuid::new_v4()),
                "deviceName": "TestPhone",
                "platform": "ios",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{exchanged}");
    let mobile_token = exchanged["sessionToken"].as_str().expect("mobile token");

    let (st, denied_start) = harness
        .req_with_token(
            Method::POST,
            "/api/personal-connections/handoff/start",
            mobile_token,
            Some(json!({
                "botId": "bot-mob",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_start}");

    let completed = perform_owner_login(
        &harness,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-mob",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "ephemeral",
            ttl_secs: None,
        },
    )
    .await;
    let session_id = completed["webSessionId"].as_str().unwrap().to_string();

    let (st, status_ok) = harness
        .req(
            Method::GET,
            &format!("/api/personal-connections/handoff/sessions/{session_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{status_ok}");
    assert_eq!(status_ok["status"], "active");
    assert_eq!(status_ok["accountId"], "acct-alpha");

    let (st, mobile_status) = harness
        .req_with_token(
            Method::GET,
            &format!("/api/personal-connections/handoff/sessions/{session_id}"),
            mobile_token,
            None,
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mobile_status}");

    let (st, switched) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": session_id,
                "botId": "bot-mob",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/switched-account"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{switched}");
    assert_eq!(switched["error"]["code"], "account_mismatch");
    assert_eq!(switched["requiresFreshLogin"], true);

    let (st, after_switch) = harness
        .req(
            Method::GET,
            &format!("/api/personal-connections/handoff/sessions/{session_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after_switch["status"], "revoked");

    harness.server.set_test_live_browser_bin(None).await;
    let (st, missing_bin) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-mob",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{missing_bin}");
    assert_eq!(missing_bin["error"]["code"], "capability_unavailable");
    assert_eq!(missing_bin["error"]["reason"], "missing_dependency");

    harness.shutdown().await;
}

#[tokio::test]
async fn slug_alias_cannot_bypass_active_handoff_lock() {
    let foreign = ForeignOriginFixture::start().await;
    let portal = AuthPortalFixture::start(foreign.port).await;
    let harness = Harness::start("slug-lock").await;
    harness.server.allow_test_bot_fixture_port(portal.port);

    {
        let db = DeskDb::open(&harness.data_dir.join("agentflow.db"), None).expect("open db");
        let _ = db.personal_install_owner(true).expect("install owner");
        db.create_bot(&json!({
            "botId": "bot-canon-id",
            "slug": "bot-slug-alias",
            "displayName": "Slugged Bot",
            "agentHarness": "codex",
            "subagentConfig": { "mode": "off" }
        }))
        .expect("create bot");
        db.upsert_bot_capability(
            "bot-canon-id",
            "browser.read",
            &json!({
                "enabled": true,
                "publicSites": [portal_site_policy(&portal.origin(), false, 60, 120, None)],
            }),
        )
        .expect("grant browser.read");
    }

    let completed = perform_owner_login(
        &harness,
        &portal,
        OwnerLoginSpec {
            bot_id: "bot-canon-id",
            account_id: "acct-alpha",
            username: "acct-alpha",
            password: "alpha-pass-1",
            persistence_mode: "ephemeral",
            ttl_secs: None,
        },
    )
    .await;
    let sess_id = completed["webSessionId"].as_str().unwrap().to_string();

    let (st, started) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/start",
            Some(json!({
                "botId": "bot-canon-id",
                "siteId": "portal-site",
                "accountId": "acct-beta",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{started}");
    let hid = started["handoffId"].as_str().unwrap().to_string();

    let (st, slug_read) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/read",
            Some(json!({
                "webSessionId": sess_id,
                "botId": "bot-slug-alias",
                "siteId": "portal-site",
                "accountId": "acct-alpha",
                "action": "list",
                "url": portal.url("/portal/items"),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{slug_read}");
    assert_eq!(slug_read["error"]["code"], "handoff_active");

    let (st, _) = harness
        .req(
            Method::POST,
            "/api/personal-connections/handoff/cancel",
            Some(json!({ "handoffId": hid })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    harness.shutdown().await;
}
