#![forbid(unsafe_code)]

use std::fs;
use std::net::SocketAddr;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_tungstenite::accept_async;
use tokio_tungstenite::tungstenite::Message;
use uuid::Uuid;

const TOKEN: &str = "qa-browser-integration-0123456789abcdef";
const SESSIONS: &str = "/api/qa/browser/sessions";
const URL: &str = "http://127.0.0.1:8123/qa";
const OTHER_URL: &str = "http://localhost:8123/other";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n\x00\x00\x00\rIHDR\x00\x00\x00\x01\x00\x00\x00\x01\x08\x04\x00\x00\x00\xb5\x1c\x0c\x02\x00\x00\x00\x0bIDATx\xda\x63\xfc\xff\x1f\x00\x03\x03\x02\x00\xef\x97\xdd\x97\x00\x00\x00\x00IEND\xaeB\x60\x82";
const PNG_BASE64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mP8/x8AAwMCAO+X3ZcAAAAASUVORK5CYII=";

#[tokio::test]
async fn browser_http_contract_over_cdp() {
    let fixture = Fixture::start().await;
    let rejected = fixture.request(Method::GET, SESSIONS, None, false).await;
    assert_eq!(rejected.status, StatusCode::UNAUTHORIZED);
    let rejected_create = fixture
        .request(Method::POST, SESSIONS, Some(json!({"url": URL})), false)
        .await;
    assert_eq!(rejected_create.status, StatusCode::UNAUTHORIZED);
    let rejected_mobile = fixture
        .request(Method::GET, "/api/qa/mobile/devices", None, false)
        .await;
    assert_eq!(rejected_mobile.status, StatusCode::UNAUTHORIZED);
    let initial = fixture.get(SESSIONS).await;
    assert_eq!(
        initial,
        json!({
            "browserAvailable": true,
            "browserPath": fixture.dir.join("browser"),
            "sessions": [],
        })
    );

    let refused = fixture
        .post(SESSIONS, json!({"url": "http://169.254.169.254"}))
        .await;
    assert_eq!(refused.status, StatusCode::FORBIDDEN);
    assert!(fixture.commands.lock().unwrap().is_empty());
    assert_eq!(fs::read_dir(fixture.profiles()).unwrap().count(), 0);

    let created = fixture
        .post(SESSIONS, json!({"url": URL, "projectId": "project-qa"}))
        .await;
    let created = created.json_at(StatusCode::CREATED);
    let id = created["session"]["sessionId"].as_str().unwrap();
    assert!(Uuid::parse_str(id).is_ok());
    assert_eq!(
        created,
        json!({"session": {
            "sessionId": id, "url": URL, "title": "Fixture page", "preset": "desktop",
            "width": 1280, "height": 800, "isMobile": false,
            "consoleErrorCount": 1, "networkErrorCount": 1, "frameSeq": 0,
        }})
    );
    let profile = fixture.profiles().join(id);
    assert_eq!(
        fs::metadata(&profile).unwrap().permissions().mode() & 0o777,
        0o700
    );

    let session_path = format!("{SESSIONS}/{id}");
    exercise_browser_actions(&fixture, &session_path).await;
    check_browser_evidence(&fixture, &session_path).await;
    check_cdp_commands(&fixture);
    check_failed_navigation_evidence(&fixture, &session_path).await;
    let closed = fixture
        .request(Method::DELETE, &session_path, None, true)
        .await;
    assert_eq!(
        closed.json_at(StatusCode::OK),
        json!({"closed": true, "sessionId": id})
    );
    assert!(!profile.exists());
    assert_eq!(fixture.get(SESSIONS).await["sessions"], json!([]));
    let missing = fixture
        .request(
            Method::GET,
            &format!("{session_path}/diagnostics"),
            None,
            true,
        )
        .await;
    assert_eq!(missing.status, StatusCode::NOT_FOUND);
    assert!(
        fixture
            .commands
            .lock()
            .unwrap()
            .iter()
            .any(|command| command["method"] == "Browser.close")
    );
    fixture.shutdown().await;
}

async fn check_failed_navigation_evidence(fixture: &Fixture, session: &str) {
    let failed = fixture
        .post(
            &format!("{session}/navigate"),
            json!({"url": "http://localhost:8123/broken"}),
        )
        .await;
    assert_eq!(failed.status, StatusCode::BAD_GATEWAY);
    let commands_before = fixture.commands.lock().unwrap().len();
    let diagnostics = fixture.get(&format!("{session}/diagnostics")).await;
    assert_eq!(fixture.commands.lock().unwrap().len(), commands_before);
    assert_eq!(diagnostics["session"]["url"], URL);
    assert_eq!(diagnostics["session"]["networkErrorCount"], 2);
    assert_eq!(
        diagnostics["networkErrors"][1]["errorText"],
        "net::ERR_CONNECTION_REFUSED"
    );
}

async fn exercise_browser_actions(fixture: &Fixture, session: &str) {
    for blocked_url in [
        "file:///etc/hosts",
        "data:text/plain,no",
        "http://user:pass@example.com",
        "http://[fe80::1]",
        "http://metadata.google.internal",
    ] {
        let result = fixture
            .post(&format!("{session}/navigate"), json!({"url": blocked_url}))
            .await;
        assert!(matches!(
            result.status,
            StatusCode::BAD_REQUEST | StatusCode::FORBIDDEN
        ));
    }
    let navigated = fixture
        .post(&format!("{session}/navigate"), json!({"url": OTHER_URL}))
        .await
        .json_at(StatusCode::OK);
    assert_eq!(navigated["session"]["url"], OTHER_URL);

    let resized = fixture
        .post(&format!("{session}/viewport"), json!({"preset": "iphone"}))
        .await
        .json_at(StatusCode::OK);
    let summary = &resized["session"];
    assert_eq!(summary["preset"], "iphone");
    assert_eq!(summary["width"], 393);
    assert_eq!(summary["height"], 852);
    assert_eq!(summary["isMobile"], true);

    for input in [
        json!({"kind": "click", "x": 22.5, "y": 40}),
        json!({"kind": "wheel", "x": 22.5, "y": 40, "deltaY": -31}),
        json!({"kind": "text", "text": "Typed from QA"}),
        json!({"kind": "key", "key": "Enter"}),
        json!({"kind": "reload"}),
        json!({"kind": "back"}),
    ] {
        fixture
            .post(&format!("{session}/input"), input)
            .await
            .json_at(StatusCode::OK);
    }
    assert_eq!(fixture.get(SESSIONS).await["sessions"][0]["url"], URL);
}

async fn check_browser_evidence(fixture: &Fixture, session: &str) {
    let screenshot = fixture
        .request(Method::GET, &format!("{session}/screenshot"), None, true)
        .await;
    assert_eq!(screenshot.status, StatusCode::OK);
    assert_eq!(screenshot.headers["content-type"], "image/png");
    assert_eq!(screenshot.headers["cache-control"], "no-store");
    assert_eq!(screenshot.bytes.as_ref(), PNG);

    let diagnostics = fixture.get(&format!("{session}/diagnostics")).await;
    assert_eq!(diagnostics["session"]["frameSeq"], 1);
    let console = &diagnostics["console"][0];
    assert_eq!(console["level"], "error");
    assert_eq!(console["tsMs"], 1_700_000_001_234_i64);
    let network = &diagnostics["networkErrors"][0];
    assert_eq!(network["status"], Value::Null);
    assert!(network["tsMs"].as_i64().unwrap() > 0);
    assert!(
        network["url"]
            .as_str()
            .unwrap()
            .contains("assets.example/path")
    );
    let diagnostics_text = diagnostics.to_string();
    for secret in [
        "fixture-console-secret",
        "fixture-network-secret",
        "fixture-query-secret",
    ] {
        assert!(
            !diagnostics_text.contains(secret),
            "{secret} escaped redaction"
        );
    }
    assert!(diagnostics_text.to_ascii_lowercase().contains("redacted"));

    let assertions =
        json!({"textContains": "Welcome", "selectorVisible": "#ready", "noConsoleErrors": true});
    let path = format!("{session}/assert");
    let result = fixture
        .post(&path, assertions.clone())
        .await
        .json_at(StatusCode::OK);
    assert_eq!(
        result,
        json!({
            "passed": false, "isAfRunDone": false,
            "checks": [
                {"name": "textContains", "passed": true, "detail": "passed"},
                {"name": "selectorVisible", "passed": true, "detail": "passed"},
                {"name": "noConsoleErrors", "passed": false, "detail": "failed"},
            ],
        })
    );
    assert_eq!(
        fixture
            .post(&path, assertions)
            .await
            .json_at(StatusCode::OK),
        result
    );
    let passing = fixture
        .post(&path, json!({"textContains": "Welcome"}))
        .await
        .json_at(StatusCode::OK);
    assert_eq!(passing["passed"], true);
    assert_eq!(passing["isAfRunDone"], false);
}

fn check_cdp_commands(fixture: &Fixture) {
    let commands = fixture.commands.lock().unwrap();
    let navigate: Vec<_> = commands
        .iter()
        .filter(|command| command["method"] == "Page.navigate")
        .collect();
    assert_eq!(navigate.len(), 2);
    assert_eq!(navigate[1]["params"]["url"], OTHER_URL);
    let metrics = commands
        .iter()
        .find(|command| {
            command["method"] == "Emulation.setDeviceMetricsOverride"
                && command["params"]["width"] == 393
        })
        .unwrap();
    assert_eq!(metrics["params"]["deviceScaleFactor"], 2);
    assert_eq!(metrics["params"]["mobile"], true);
    assert!(commands.iter().any(|command| {
        command["method"] == "Emulation.setTouchEmulationEnabled"
            && command["params"]["enabled"] == true
    }));
    assert!(commands.iter().any(|command| {
        command["method"] == "Emulation.setUserAgentOverride"
            && command["params"]["userAgent"]
                .as_str()
                .unwrap()
                .contains("iPhone")
    }));
    let mouse: Vec<_> = commands
        .iter()
        .filter(|command| command["method"] == "Input.dispatchMouseEvent")
        .collect();
    assert_eq!(
        mouse
            .iter()
            .map(|command| command["params"]["type"].as_str().unwrap())
            .collect::<Vec<_>>(),
        ["mousePressed", "mouseReleased", "mouseWheel"]
    );
    assert_eq!(mouse[0]["params"]["x"], 22.5);
    assert_eq!(mouse[2]["params"]["deltaY"], -31.0);
    assert!(commands.iter().any(|command| {
        command["method"] == "Input.insertText" && command["params"]["text"] == "Typed from QA"
    }));
    assert!(commands.iter().any(|command| {
        command["method"] == "Input.dispatchKeyEvent" && command["params"]["key"] == "Enter"
    }));
    assert!(commands.iter().any(|command| {
        command["method"] == "Runtime.evaluate"
            && command["params"]["contextId"] == 1
            && command["params"]["expression"]
                .as_str()
                .unwrap()
                .contains("input[type=\"password\"]")
    }));
}

#[tokio::test]
async fn startup_sweeps_profiles_and_shutdown_closes_live_sessions() {
    let fixture = Fixture::start().await;
    let created = fixture
        .post(
            SESSIONS,
            json!({"preset": null, "url": null, "projectId": null}),
        )
        .await
        .json_at(StatusCode::CREATED);
    assert_eq!(created["session"]["url"], "about:blank");
    let profile = fixture
        .profiles()
        .join(created["session"]["sessionId"].as_str().unwrap());
    let directory = fixture.dir.clone();
    let commands = Arc::clone(&fixture.commands);
    assert!(profile.exists());
    let ios = fixture
        .post(
            "/api/qa/mobile/devices/ios/8010C576-41B5-4C64-BA6C-8D3CE304109B/element-action",
            json!({"action": "tap", "text": "Login"}),
        )
        .await
        .json_at(StatusCode::NOT_IMPLEMENTED);
    assert_eq!(ios["error"]["code"], "capability_unavailable");
    assert_eq!(ios["error"]["capability"], "qa.ios_simulator_advanced");
    assert_eq!(ios["error"]["reason"], "unsupported_platform");
    fixture.shutdown().await;
    assert!(!profile.exists());
    assert!(!directory.exists());
    assert!(
        commands
            .lock()
            .unwrap()
            .iter()
            .any(|command| command["method"] == "Browser.close")
    );
}

async fn socks5_connect_ipv4(proxy: SocketAddr, ip: [u8; 4], port: u16) -> (TcpStream, u8) {
    let mut stream = TcpStream::connect(proxy).await.unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    let mut greeting = [0; 2];
    stream.read_exact(&mut greeting).await.unwrap();
    assert_eq!(greeting, [5, 0]);
    let [high, low] = port.to_be_bytes();
    let [a, b, c, d] = ip;
    stream
        .write_all(&[5, 1, 0, 1, a, b, c, d, high, low])
        .await
        .unwrap();
    let mut reply = [0; 10];
    stream.read_exact(&mut reply).await.unwrap();
    (stream, reply[1])
}

async fn socks5_connect_domain(proxy: SocketAddr, host: &str, port: u16) -> (TcpStream, u8) {
    let mut stream = TcpStream::connect(proxy).await.unwrap();
    stream.write_all(&[5, 1, 0]).await.unwrap();
    let mut greeting = [0; 2];
    stream.read_exact(&mut greeting).await.unwrap();
    assert_eq!(greeting, [5, 0]);
    let host_bytes = host.as_bytes();
    let mut req = Vec::with_capacity(7 + host_bytes.len());
    req.extend_from_slice(&[5, 1, 0, 3, u8::try_from(host_bytes.len()).unwrap()]);
    req.extend_from_slice(host_bytes);
    req.extend_from_slice(&port.to_be_bytes());
    stream.write_all(&req).await.unwrap();
    let mut reply = [0; 10];
    stream.read_exact(&mut reply).await.unwrap();
    (stream, reply[1])
}

#[tokio::test]
async fn qa_browser_proxy_blocks_main_server_and_ssh_attach_ports() {
    let fixture = Fixture::start_with_headless(true).await;
    let main_port = fixture.server.port();
    assert!(main_port > 0);
    let attach_port = fixture
        .server
        .ssh_attach_port()
        .expect("ssh_attach_port active");
    assert!(attach_port > 0);
    assert_ne!(main_port, attach_port);

    let created = fixture
        .post(
            SESSIONS,
            json!({"preset": null, "url": null, "projectId": null}),
        )
        .await
        .json_at(StatusCode::CREATED);
    let id = created["session"]["sessionId"].as_str().unwrap();
    let proxy_raw = fs::read_to_string(fixture.profiles().join(id).join("TestProxyAddr")).unwrap();
    let proxy_addr: SocketAddr = proxy_raw.trim().parse().unwrap();

    assert_eq!(
        socks5_connect_ipv4(proxy_addr, [127, 0, 0, 1], main_port)
            .await
            .1,
        2
    );
    assert_eq!(
        socks5_connect_domain(proxy_addr, "localhost", main_port)
            .await
            .1,
        2
    );
    assert_eq!(
        socks5_connect_ipv4(proxy_addr, [127, 0, 0, 1], attach_port)
            .await
            .1,
        2
    );
    assert_eq!(
        socks5_connect_domain(proxy_addr, "localhost", attach_port)
            .await
            .1,
        2
    );

    let dev_listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
    let dev_port = dev_listener.local_addr().unwrap().port();
    let (mut dev_stream, dev_status) =
        socks5_connect_ipv4(proxy_addr, [127, 0, 0, 1], dev_port).await;
    assert_eq!(dev_status, 0);
    let (mut accepted, _) = dev_listener.accept().await.unwrap();
    accepted.write_all(b"ok").await.unwrap();
    let mut buf = [0; 2];
    dev_stream.read_exact(&mut buf).await.unwrap();
    assert_eq!(&buf, b"ok");

    let closed = fixture
        .request(Method::DELETE, &format!("{SESSIONS}/{id}"), None, true)
        .await;
    assert_eq!(closed.status, StatusCode::OK);
    fixture.shutdown().await;
}

struct Fixture {
    dir: PathBuf,
    server: RunningServer,
    commands: Arc<Mutex<Vec<Value>>>,
    cdp_task: JoinHandle<()>,
}

impl Fixture {
    async fn start() -> Self {
        Self::start_with_headless(false).await
    }

    async fn start_with_headless(headless_host: bool) -> Self {
        let dir = std::env::temp_dir().join(format!("qa-browser-test-{}", Uuid::new_v4()));
        let profiles = dir.join("qa-browser-profiles");
        let stale = profiles.join(Uuid::new_v4().to_string());
        fs::create_dir_all(&stale).unwrap();

        let listener = TcpListener::bind(("127.0.0.1", 0)).await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let commands = Arc::new(Mutex::new(Vec::new()));
        let cdp_task = tokio::spawn(fake_browser(listener, Arc::clone(&commands)));
        let binary = dir.join("browser");
        fs::write(
            &binary,
            format!(
                r#"#!/bin/sh
profile=
headless=
proxy=
for arg in "$@"; do
    case "$arg" in
        --user-data-dir=*) profile="${{arg#*=}}" ;;
        --headless=new) headless=yes ;;
        --proxy-server=socks5://127.0.0.1:*) proxy="${{arg#--proxy-server=socks5://}}" ;;
    esac
done
test -n "$profile" && test -n "$headless" && test -n "$proxy" || exit 1
printf '%s\n' "$proxy" > "$profile/TestProxyAddr"
printf '%s\n' '{port}' '/devtools/browser/fixture' > "$profile/DevToolsActivePort"
exec /bin/sleep 120
"#
            ),
        )
        .unwrap();
        fs::set_permissions(&binary, fs::Permissions::from_mode(0o700)).unwrap();
        let server = spawn_server(
            Config {
                host: "127.0.0.1".into(),
                port: 0,
                attach_port: None,
                token: TOKEN.into(),
                version: "test".into(),
                host_mode: HostMode::Normal,
                headless_host,
                enable_ssh_attach: false,
                instance_id: "fixture".into(),
                legacy_upstream: None,
                shadow_log: None,
                allowed_origins: Vec::new(),
                resume_cmd: None,
                lock_home: dir.clone(),
                data_dir: None,
                web_dir: None,
                migrations_dir: None,
            },
            None,
        )
        .await
        .unwrap();
        assert!(!stale.exists());
        server.set_test_qa_browser_bin(binary).await;
        Self {
            dir,
            server,
            commands,
            cdp_task,
        }
    }

    fn profiles(&self) -> PathBuf {
        self.dir.join("qa-browser-profiles")
    }

    async fn get(&self, path: &str) -> Value {
        self.request(Method::GET, path, None, true)
            .await
            .json_at(StatusCode::OK)
    }

    async fn post(&self, path: &str, value: Value) -> HttpReply {
        self.request(Method::POST, path, Some(value), true).await
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        value: Option<Value>,
        auth: bool,
    ) -> HttpReply {
        let stream = TcpStream::connect(self.server.local_addr).await.unwrap();
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .unwrap();
        tokio::spawn(connection);
        let mut request = Request::builder()
            .method(method)
            .uri(path)
            .header("host", self.server.local_addr.to_string())
            .header("content-type", "application/json");
        if auth {
            request = request.header("authorization", format!("Bearer {TOKEN}"));
        }
        let body = value.map_or_else(Bytes::new, |json| json.to_string().into());
        let response = sender
            .send_request(request.body(Full::new(body)).unwrap())
            .await
            .unwrap();
        let (parts, body) = response.into_parts();
        HttpReply {
            status: parts.status,
            headers: parts.headers,
            bytes: body.collect().await.unwrap().to_bytes(),
        }
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        assert_eq!(
            fs::read_dir(self.dir.join("qa-browser-profiles"))
                .unwrap()
                .count(),
            0
        );
        self.cdp_task.abort();
        fs::remove_dir_all(self.dir).unwrap();
    }
}

struct HttpReply {
    status: StatusCode,
    headers: hyper::HeaderMap,
    bytes: Bytes,
}

impl HttpReply {
    fn json_at(&self, status: StatusCode) -> Value {
        assert_eq!(
            self.status,
            status,
            "{}",
            String::from_utf8_lossy(&self.bytes)
        );
        serde_json::from_slice(&self.bytes).unwrap()
    }
}

async fn fake_browser(listener: TcpListener, commands: Arc<Mutex<Vec<Value>>>) {
    while let Ok((stream, _)) = listener.accept().await {
        let mut socket = accept_async(stream).await.unwrap();
        let mut page = FakePage {
            url: "about:blank".into(),
            sequence: 0,
        };
        while let Some(Ok(Message::Text(message))) = socket.next().await {
            let request: Value = serde_json::from_str(message.as_str()).unwrap();
            commands.lock().unwrap().push(request.clone());
            let mut events = Vec::new();
            let result = page.command(&request, &mut events);
            for event in events {
                socket
                    .send(Message::Text(event.to_string().into()))
                    .await
                    .unwrap();
            }
            let response = json!({"id": request["id"], "result": result});
            socket
                .send(Message::Text(response.to_string().into()))
                .await
                .unwrap();
            if request["method"] == "Browser.close" {
                break;
            }
        }
    }
}

struct FakePage {
    url: String,
    sequence: u32,
}

impl FakePage {
    fn command(&mut self, request: &Value, events: &mut Vec<Value>) -> Value {
        let method = request["method"].as_str().unwrap();
        match method {
            "Target.getTargets" => json!({"targetInfos": [{"type": "page", "targetId": "page"}]}),
            "Target.attachToTarget" => json!({"sessionId": "target"}),
            "Browser.getVersion" => json!({"userAgent": "Fixture desktop"}),
            "Page.getFrameTree" => json!({"frameTree": {"frame": {"id": "frame"}}}),
            "Page.createIsolatedWorld" => json!({"executionContextId": 1}),
            "Page.getNavigationHistory" => {
                json!({"currentIndex": 1, "entries": [{"url": URL, "id": 17}, {"url": self.url, "id": 18}]})
            }
            "Page.captureScreenshot" => json!({"data": PNG_BASE64}),
            "Page.navigate" => {
                self.url = request["params"]["url"].as_str().unwrap().to_owned();
                if self.url.ends_with("/broken") {
                    events.push(event(
                        "Network.loadingFailed",
                        json!({
                            "requestId": "broken", "errorText": "net::ERR_CONNECTION_REFUSED",
                        }),
                    ));
                    self.url = "chrome-error://chromewebdata/".into();
                    self.navigation_events(events);
                    return json!({"errorText": "net::ERR_CONNECTION_REFUSED"});
                }
                self.navigation_events(events);
                if self.sequence == 1 {
                    diagnostic_events(events);
                }
                json!({"loaderId": self.sequence.to_string()})
            }
            "Page.reload" | "Page.navigateToHistoryEntry" => {
                if method == "Page.navigateToHistoryEntry" {
                    assert_eq!(request["params"]["entryId"], 17);
                    self.url = URL.into();
                }
                self.navigation_events(events);
                json!({})
            }
            "Runtime.evaluate" => self.evaluate(&request["params"]),
            _ => json!({}),
        }
    }

    fn navigation_events(&mut self, events: &mut Vec<Value>) {
        self.sequence += 1;
        events.extend([
            json!({"method": "Target.targetInfoChanged", "params": {"targetInfo": {
                "targetId": "page", "url": self.url, "title": "Fixture page",
            }}}),
            event("Page.frameNavigated", json!({"frame": {"id": "frame", "url": self.url}})),
            event("Page.lifecycleEvent", json!({
                "frameId": "frame", "name": "DOMContentLoaded", "loaderId": self.sequence.to_string(),
            })),
        ]);
    }

    fn evaluate(&self, params: &Value) -> Value {
        let expression = params["expression"].as_str().unwrap();
        let value = if expression.contains("document.title") {
            json!({"url": self.url, "title": if self.url == "about:blank" { "" } else { "Fixture page" }})
        } else {
            json!({"textContains": expression.contains("\"Welcome\""), "selectorVisible": expression.contains("\"#ready\"")})
        };
        json!({"result": {"value": value}})
    }
}

fn diagnostic_events(events: &mut Vec<Value>) {
    events.extend([
        event("Runtime.consoleAPICalled", json!({
            "type": "error", "timestamp": 1_700_000_001_234_i64,
            "args": [{"value": "Authorization: Bearer fixture-console-secret"}],
        })),
        event("Network.requestWillBeSent", json!({
            "requestId": "asset", "request": {"url": "https://assets.example/path?token=fixture-query-secret"},
        })),
        event("Network.loadingFailed", json!({
            "requestId": "asset", "errorText": "Authorization: Bearer fixture-network-secret",
        })),
    ]);
}

fn event(method: &str, params: Value) -> Value {
    json!({"method": method, "params": params, "sessionId": "target"})
}
