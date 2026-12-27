#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

const OWNER: &str = "bot-switch-owner-token-0123456789abcdef";
const PHONE: &str = "cds_2662_phone_0123456789abcdef0123456789";
const PROJECT_PHONE: &str = "cds_2662_project_phone_0123456789abcdef01";
const READONLY_PHONE: &str = "cds_2662_readonly_phone_0123456789abcdef0";
const BLOCKED_URL: &str = "http://169.254.169.254/latest/meta-data/";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn migrations_dir() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle")
}

fn write_phones(data_dir: &Path, port: u16) {
    let expires_at = (chrono::Utc::now() + chrono::Duration::hours(2)).to_rfc3339();
    let devices: Vec<Value> = [
        ("phone", PHONE, "mobile:standard", json!([])),
        (
            "project-phone",
            PROJECT_PHONE,
            "mobile:standard",
            json!(["project-a"]),
        ),
        (
            "readonly-phone",
            READONLY_PHONE,
            "mobile:readonly",
            json!([]),
        ),
    ]
    .into_iter()
    .map(|(id, token, scope, project_ids)| {
        let hash: String = Sha256::digest(token.as_bytes())
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        json!({
            "id": id, "tokenHash": hash, "label": id, "scope": scope,
            "boundHost": format!("127.0.0.1:{port}"),
            "expiresAt": expires_at, "projectIds": project_ids
        })
    })
    .collect();
    fs::write(
        data_dir.join("remote-access.json"),
        json!({ "devices": devices }).to_string(),
    )
    .expect("write remote-access");
}

struct Desk {
    root: PathBuf,
    server: RunningServer,
}

impl Desk {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|elapsed| elapsed.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-bot-switch-{label}-{}-{nanos}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        for name in ["data", "lock", "home", "bin"] {
            fs::create_dir_all(root.join(name)).expect("create dir");
        }
        let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("reserve port");
        let port = listener.local_addr().expect("addr").port();
        drop(listener);
        write_phones(&root.join("data"), port);
        let config = Config {
            port,
            host: "127.0.0.1".to_string(),
            token: OWNER.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: root.join("lock"),
            data_dir: Some(root.join("data")),
            web_dir: None,
            migrations_dir: Some(migrations_dir()),
            version: "0.0.0-bot-switch".to_string(),
            instance_id: format!("bot-switch-{label}"),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, root.join("home"), root.join("bin"), true)
                .await
                .expect("spawn server");
        Self { root, server }
    }

    async fn send_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let port = self.server.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {token}"));
        if body.is_some() {
            request = request.header("content-type", "application/json");
        }
        let bytes = body.map(|body| body.to_string()).unwrap_or_default();
        let response = sender
            .send_request(
                request
                    .body(Full::new(bytes::Bytes::from(bytes)))
                    .expect("request"),
            )
            .await
            .expect("send");
        let status = response.status();
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("collect")
            .to_bytes();
        (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
    }

    async fn send(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.send_as(OWNER, method, path, body).await
    }

    async fn create_bot(&self, slug: &str, extra: Value) -> String {
        let mut body = json!({
            "slug": slug, "displayName": slug, "role": "ops", "kind": "specialist",
            "capabilities": []
        });
        for (name, value) in extra.as_object().expect("extra") {
            body[name] = value.clone();
        }
        let (status, created) = self.send(Method::POST, "/api/bots", Some(body)).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["bot"]["botId"].as_str().expect("botId").to_string()
    }

    async fn grant(&self, bot: &str, capability: &str, scope: Value) {
        let (status, body) = self
            .send(
                Method::PUT,
                &format!("/api/bots/{bot}/capabilities"),
                Some(json!({ "capability": capability, "scope": scope })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
    }

    async fn stored(&self, bot: &str) -> Value {
        let (status, body) = self
            .send(Method::GET, &format!("/api/bots/{bot}/capabilities"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let mut stored = json!({});
        for entry in body["capabilities"].as_array().expect("capabilities") {
            stored[entry["capability"].as_str().expect("capability")] = entry["scope"].clone();
        }
        stored
    }

    async fn detail(&self, bot: &str) -> Value {
        let (status, body) = self
            .send(Method::GET, &format!("/api/bots/{bot}"), None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn shown(&self, bot: &str) -> Vec<String> {
        self.detail(bot).await["capabilities"]
            .as_array()
            .expect("detail capabilities")
            .iter()
            .map(|entry| entry["capability"].as_str().expect("name").to_string())
            .collect()
    }

    async fn patch(&self, bot: &str, capabilities: Value) -> (StatusCode, Value) {
        self.send(
            Method::PATCH,
            &format!("/api/bots/{bot}"),
            Some(json!({ "capabilities": capabilities })),
        )
        .await
    }

    async fn action_code(&self, bot: &str, action: Value) -> String {
        let (_, body) = self
            .send(
                Method::POST,
                &format!("/api/bots/{bot}/browser/action"),
                Some(action),
            )
            .await;
        body["error"]["code"]
            .as_str()
            .unwrap_or_else(|| panic!("error code: {body}"))
            .to_string()
    }

    async fn open_code(&self, bot: &str) -> String {
        self.action_code(bot, json!({ "tool": "browser_open", "url": BLOCKED_URL }))
            .await
    }

    async fn open_page_code(&self, bot: &str) -> String {
        self.action_code(
            bot,
            json!({ "tool": "browser_open", "url": "https://example.com" }),
        )
        .await
    }

    async fn click_code(&self, bot: &str) -> String {
        self.action_code(bot, json!({ "tool": "browser_click", "selector": "#go" }))
            .await
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn read_on() -> Value {
    json!({ "capability": "browser.read", "scopeJson": "{\"enabled\":true}" })
}

fn interact_on() -> Value {
    json!({ "capability": "browser.interact", "scopeJson": "{}" })
}

fn code(body: &Value) -> &str {
    body["error"]["code"].as_str().unwrap_or_default()
}

#[tokio::test]
async fn browser_switch_is_saved_and_checked_at_the_next_action_for_every_provider() {
    let desk = Desk::start("switch").await;
    let providers = SupportedProvider::ALL
        .iter()
        .map(|provider| provider.id())
        .chain(["never-registered"]);
    for provider in providers {
        let bot = desk
            .create_bot(
                &format!("switch-{provider}"),
                json!({ "agentHarness": provider }),
            )
            .await;
        assert_eq!(
            desk.open_code(&bot).await,
            "browser_read_capability_required",
            "{provider}"
        );

        let (status, body) = desk.patch(&bot, json!([read_on()])).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {body}");
        assert_eq!(desk.shown(&bot).await, ["browser.read"], "{provider}");
        assert_eq!(
            desk.open_code(&bot).await,
            "blocked_ssrf_destination",
            "{provider}"
        );
        assert_eq!(
            desk.open_page_code(&bot).await,
            "origin_not_allowed",
            "{provider}"
        );
        assert_eq!(
            desk.click_code(&bot).await,
            "browser_interact_capability_required",
            "{provider}"
        );

        let (status, body) = desk.patch(&bot, json!([read_on(), interact_on()])).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {body}");
        assert_eq!(
            desk.shown(&bot).await,
            ["browser.interact", "browser.read"],
            "{provider}"
        );
        assert_eq!(
            desk.click_code(&bot).await,
            "browser_not_open",
            "{provider}"
        );

        let (status, body) = desk.patch(&bot, json!([])).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {body}");
        assert!(desk.shown(&bot).await.is_empty(), "{provider}");
        assert_eq!(desk.stored(&bot).await, json!({}), "{provider}");
        assert_eq!(
            desk.open_code(&bot).await,
            "browser_read_capability_required",
            "{provider}"
        );
    }

    let created_on = desk
        .create_bot(
            "created-on",
            json!({ "capabilities": [read_on(), interact_on()] }),
        )
        .await;
    assert_eq!(
        desk.shown(&created_on).await,
        ["browser.interact", "browser.read"]
    );
    assert_eq!(desk.click_code(&created_on).await, "browser_not_open");
    desk.shutdown().await;
}

#[tokio::test]
async fn browser_switch_keeps_every_other_capability_and_scope() {
    let desk = Desk::start("others").await;
    let bot = desk.create_bot("others", json!({})).await;
    let project = json!({ "projectIds": ["p1"] });
    let read = json!({ "enabled": true, "allowedOrigins": ["https://example.com"] });
    desk.grant(&bot, "project.read", project.clone()).await;
    desk.grant(&bot, "browser.read", read.clone()).await;

    let project_from_web = json!({ "capability": "project.read", "scopeJson": "{}" });
    let (status, body) = desk
        .patch(&bot, json!([project_from_web, read_on(), interact_on()]))
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        desk.stored(&bot).await,
        json!({ "project.read": project, "browser.read": read, "browser.interact": {} })
    );

    desk.grant(
        &bot,
        "computer.app",
        json!({ "bundleIds": ["com.example.app"] }),
    )
    .await;
    let (status, body) = desk.patch(&bot, json!([project_from_web])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        desk.stored(&bot).await,
        json!({
            "project.read": project,
            "computer.app": { "bundleIds": ["com.example.app"] }
        })
    );

    let (status, body) = desk
        .send(
            Method::PATCH,
            &format!("/api/bots/{bot}"),
            Some(json!({ "displayName": "Renamed" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(desk.shown(&bot).await, ["computer.app", "project.read"]);

    desk.grant(
        &bot,
        "browser.read",
        json!({ "enabled": false, "allowedOrigins": ["https://example.com"] }),
    )
    .await;
    assert_eq!(desk.shown(&bot).await, ["computer.app", "project.read"]);
    let (status, body) = desk.patch(&bot, json!([read_on()])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(desk.stored(&bot).await["browser.read"], read);

    desk.grant(
        &bot,
        "browser.read",
        json!({ "enabled": true, "allowInteract": false }),
    )
    .await;
    let (status, body) = desk.patch(&bot, json!([read_on(), interact_on()])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(desk.click_code(&bot).await, "browser_not_open");

    desk.grant(&bot, "browser.read", json!({ "enabled": false }))
        .await;
    assert_eq!(desk.shown(&bot).await, ["computer.app", "project.read"]);
    let (status, body) = desk.patch(&bot, json!([read_on()])).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(
        desk.shown(&bot).await,
        ["browser.read", "computer.app", "project.read"]
    );
    assert_eq!(
        desk.click_code(&bot).await,
        "browser_interact_capability_required"
    );
    desk.shutdown().await;
}

#[tokio::test]
async fn capability_list_that_cannot_be_saved_is_refused_and_changes_nothing() {
    let desk = Desk::start("refused").await;
    let bot = desk.create_bot("refused", json!({})).await;
    desk.grant(&bot, "project.read", json!({ "projectIds": ["p1"] }))
        .await;
    let before = desk.stored(&bot).await;

    let bad = StatusCode::BAD_REQUEST;
    let conflict = StatusCode::CONFLICT;
    let refused = [
        (
            bad,
            "invalid_capability",
            json!([read_on(), { "capability": "browser.everything", "scopeJson": "{}" }]),
        ),
        (
            bad,
            "invalid_capability",
            json!([read_on(), { "scopeJson": "{}" }]),
        ),
        (bad, "invalid_capability", json!([read_on(), read_on()])),
        (bad, "invalid_capability", json!([interact_on()])),
        (
            bad,
            "invalid_capability",
            json!([{ "capability": "browser.read", "scopeJson": "{}", "granted": false }]),
        ),
        (bad, "invalid_capability", json!({ "browser.read": true })),
        (
            bad,
            "invalid_capability_scope",
            json!([{ "capability": "browser.read", "scopeJson": "not json" }]),
        ),
        (
            bad,
            "invalid_capability_scope",
            json!([{ "capability": "browser.read", "scopeJson": "{\"enabled\":false}" }]),
        ),
        (
            bad,
            "invalid_capability_scope",
            json!([{
                "capability": "browser.read",
                "scopeJson": "{\"enabled\":true,\"allowedOrigins\":[\"https://example.com\"]}"
            }]),
        ),
        (
            conflict,
            "bot_capabilities_changed",
            json!([read_on(), { "capability": "computer.app", "scopeJson": "{}" }]),
        ),
        (
            conflict,
            "bot_capabilities_changed",
            json!([read_on(), {
                "capability": "project.read", "scopeJson": "{\"projectIds\":[\"p1\",\"p2\"]}"
            }]),
        ),
    ];
    for (expected, expected_code, capabilities) in refused {
        let (status, body) = desk
            .send(
                Method::PATCH,
                &format!("/api/bots/{bot}"),
                Some(json!({ "displayName": "Changed", "capabilities": capabilities })),
            )
            .await;
        assert_eq!(status, expected, "{capabilities} {body}");
        assert_eq!(code(&body), expected_code, "{capabilities} {body}");
        assert_eq!(desk.stored(&bot).await, before, "{capabilities}");
        assert_eq!(
            desk.detail(&bot).await["bot"]["displayName"],
            "refused",
            "{capabilities}"
        );
    }

    let (status, body) = desk
        .send(
            Method::POST,
            "/api/bots",
            Some(json!({
                "slug": "never-made", "displayName": "never-made", "role": "ops",
                "capabilities": [{ "capability": "browser.everything", "scopeJson": "{}" }]
            })),
        )
        .await;
    assert_eq!(status, bad, "{body}");
    assert_eq!(code(&body), "invalid_capability", "{body}");
    let (status, bots) = desk.send(Method::GET, "/api/bots", None).await;
    assert_eq!(status, StatusCode::OK, "{bots}");
    assert!(!bots.to_string().contains("never-made"), "{bots}");
    desk.shutdown().await;
}

#[tokio::test]
async fn a_stale_screen_cannot_undo_what_another_screen_saved_for_every_provider() {
    let desk = Desk::start("stale").await;
    let project = json!({ "projectIds": ["p1"] });
    let providers = SupportedProvider::ALL
        .iter()
        .map(|provider| provider.id())
        .chain(["never-registered"]);
    for provider in providers {
        let bot = desk
            .create_bot(
                &format!("stale-{provider}"),
                json!({ "agentHarness": provider, "capabilities": [read_on(), interact_on()] }),
            )
            .await;
        desk.grant(&bot, "project.read", project.clone()).await;
        let path = format!("/api/bots/{bot}");
        let save = async |seen: &Value, wanted: Value| {
            desk.send(
                Method::PATCH,
                &path,
                Some(json!({
                    "displayName": "Changed",
                    "capabilities": wanted,
                    "expectedCapabilities": seen
                })),
            )
            .await
        };

        let seen_by_both = desk.detail(&bot).await["capabilities"].clone();
        let (status, body) = save(&seen_by_both, json!([])).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {body}");
        assert_eq!(desk.shown(&bot).await, ["project.read"], "{provider}");
        desk.send(Method::PATCH, &path, Some(json!({ "displayName": "Kept" })))
            .await;

        let (status, body) = save(&seen_by_both, json!([read_on()])).await;
        assert_eq!(status, StatusCode::CONFLICT, "{provider}: {body}");
        assert_eq!(code(&body), "bot_capabilities_changed", "{provider}");
        assert_eq!(desk.shown(&bot).await, ["project.read"], "{provider}");
        assert_eq!(
            desk.detail(&bot).await["bot"]["displayName"],
            "Kept",
            "{provider}"
        );
        assert_eq!(
            desk.open_code(&bot).await,
            "browser_read_capability_required",
            "{provider}"
        );

        let reloaded = desk.detail(&bot).await["capabilities"].clone();
        desk.grant(&bot, "project.read", json!({ "projectIds": ["p2"] }))
            .await;
        let (status, body) = save(&reloaded, json!([read_on()])).await;
        assert_eq!(status, StatusCode::CONFLICT, "{provider}: {body}");

        let reloaded = desk.detail(&bot).await["capabilities"].clone();
        let (status, body) = save(&reloaded, json!([read_on()])).await;
        assert_eq!(status, StatusCode::OK, "{provider}: {body}");
        assert_eq!(
            desk.shown(&bot).await,
            ["browser.read", "project.read"],
            "{provider}"
        );

        for unseen in [json!({}), json!({ "expectedCapabilities": null })] {
            let mut old_app = json!({ "capabilities": [] });
            for (name, value) in unseen.as_object().expect("fields") {
                old_app[name] = value.clone();
            }
            let (status, body) = desk.send(Method::PATCH, &path, Some(old_app)).await;
            assert_eq!(status, StatusCode::OK, "{provider}: {body}");
            assert_eq!(desk.shown(&bot).await, ["project.read"], "{provider}");
        }
    }
    desk.shutdown().await;
}

#[tokio::test]
async fn a_malformed_expected_list_is_refused_and_changes_nothing() {
    let desk = Desk::start("expected").await;
    let bot = desk
        .create_bot("expected", json!({ "capabilities": [read_on()] }))
        .await;
    let before = desk.stored(&bot).await;
    let path = format!("/api/bots/{bot}");
    for body in [
        json!({ "capabilities": [], "expectedCapabilities": { "browser.read": true } }),
        json!({ "capabilities": [], "expectedCapabilities": ["browser.read"] }),
        json!({ "capabilities": [], "expectedCapabilities": [{ "capability": "browser.read" }] }),
        json!({ "capabilities": [], "expectedCapabilities": [read_on(), read_on()] }),
        json!({
            "capabilities": [],
            "expectedCapabilities": [{ "capability": "browser.read", "scopeJson": "{}", "on": true }]
        }),
        json!({ "displayName": "Changed", "expectedCapabilities": [read_on()] }),
    ] {
        let (status, answer) = desk.send(Method::PATCH, &path, Some(body.clone())).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{body} {answer}");
        assert_eq!(code(&answer), "invalid_capability", "{body} {answer}");
        assert_eq!(desk.stored(&bot).await, before, "{body}");
        assert_eq!(
            desk.detail(&bot).await["bot"]["displayName"],
            "expected",
            "{body}"
        );
    }
    desk.shutdown().await;
}

#[tokio::test]
async fn only_the_owner_and_an_unrestricted_phone_can_change_capabilities() {
    let desk = Desk::start("actors").await;
    let bot = desk.create_bot("actors", json!({})).await;
    let bot_token = "bot-switch-mcp-token-0123456789abcdef";
    DeskDb::open(
        &desk.root.join("data").join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db")
    .issue_mcp_token(bot_token, "bot", &bot, None)
    .expect("issue bot token");

    let bot_path = format!("/api/bots/{bot}");
    let list_path = format!("{bot_path}/capabilities");
    let grant = json!({ "capability": "browser.read", "scope": { "enabled": true } });
    let requests = [
        (
            Method::PATCH,
            bot_path.clone(),
            Some(json!({ "capabilities": [read_on()] })),
        ),
        (
            Method::POST,
            "/api/bots".to_string(),
            Some(json!({
                "slug": "by-other", "displayName": "by-other", "role": "ops",
                "capabilities": [read_on()]
            })),
        ),
        (Method::PUT, list_path.clone(), Some(grant.clone())),
        (Method::POST, list_path.clone(), Some(grant)),
        (Method::DELETE, format!("{list_path}/project.read"), None),
    ];
    desk.grant(&bot, "project.read", json!({ "projectIds": ["project-a"] }))
        .await;
    let before = desk.stored(&bot).await;
    for (who, token, expected) in [
        ("bot", bot_token, StatusCode::UNAUTHORIZED),
        ("project phone", PROJECT_PHONE, StatusCode::FORBIDDEN),
        ("read-only phone", READONLY_PHONE, StatusCode::FORBIDDEN),
    ] {
        for (method, path, body) in &requests {
            let (status, response) = desk
                .send_as(token, method.clone(), path, body.clone())
                .await;
            assert_eq!(status, expected, "{who} {method} {path}: {response}");
            assert_eq!(desk.stored(&bot).await, before, "{who} {method} {path}");
        }
    }
    let (_, bots) = desk.send(Method::GET, "/api/bots", None).await;
    assert!(!bots.to_string().contains("by-other"), "{bots}");

    let (status, body) = desk
        .send_as(
            PROJECT_PHONE,
            Method::PATCH,
            &bot_path,
            Some(json!({ "displayName": "From phone" })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, body) = desk
        .send_as(
            PHONE,
            Method::PATCH,
            &bot_path,
            Some(json!({ "capabilities": [read_on()] })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(desk.shown(&bot).await, ["browser.read", "project.read"]);
    desk.shutdown().await;
}
