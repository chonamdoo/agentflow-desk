#![forbid(unsafe_code)]

use std::fs;
use std::net::Ipv4Addr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::auth::IngressMode;
use af_desk_server::batch2_state::{PairExchangeInput, QaNodeGrantScope};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::live_surface_sessions::{
    InputSinkFuture, LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE, LiveSurfaceBroadcast,
    LiveSurfaceInputSink, LiveSurfaceSessionManager,
};
use af_desk_server::server::{
    MAX_CONCURRENT_CONNECTIONS, RunningServer, serve_ingress_listener,
    spawn_server_with_isolated_discovery,
};
use af_protocol::live_surface::{
    LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS, LIVE_SURFACE_ERROR_CONTROL_NOT_HELD,
    LIVE_SURFACE_ERROR_DEVICE_LOCKED, LIVE_SURFACE_ERROR_FORBIDDEN,
    LIVE_SURFACE_ERROR_INVALID_INPUT, LIVE_SURFACE_ERROR_SENSITIVE_SCREEN,
    LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH, LIVE_SURFACE_ERROR_TICKET_INVALID,
    LIVE_SURFACE_ERROR_VIEWER_LIMIT, LIVE_SURFACE_FRAME_VERSION, LIVE_SURFACE_TICKET_SCOPE,
    LiveSurfaceFrameCodec, LiveSurfaceFrameHeader, LiveSurfaceInputAction, LiveSurfaceKind,
    LiveSurfaceListResponse, LiveSurfaceServerMessage, LiveSurfaceState, LiveSurfaceSummary,
    LiveSurfaceTicketResponse, LiveSurfaceViewerMode, decode_live_surface_frame,
};
use futures_util::{SinkExt, StreamExt};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TOKEN: &str = "live-surface-e2e-token-0123456789abcdef";
const REST_AND_TICKET_FIXTURE: &str =
    include_str!("../../../../../design/fixtures/live-surface/v1/01-rest-and-ticket.json");
const WS_CONTROL_FIXTURE: &str =
    include_str!("../../../../../design/fixtures/live-surface/v1/02-ws-control-and-input.json");
const ACCESS_AND_CAPS_FIXTURE: &str = include_str!(
    "../../../../../design/fixtures/live-surface/v1/04-access-control-and-capabilities.json"
);

static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-d21-s1-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct TestHarness {
    server: RunningServer,
    data_dir: PathBuf,
    lock_home: PathBuf,
    allowed_project_id: String,
    foreign_project_id: String,
    allowed_session_id: String,
    foreign_session_id: String,
}

impl TestHarness {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let allowed_repo = root.join("repo-allowed");
        let foreign_repo = root.join("repo-foreign");
        fs::create_dir_all(&home_dir).expect("home dir");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&allowed_repo).expect("allowed repo");
        fs::create_dir_all(&foreign_repo).expect("foreign repo");

        let config = Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: Some(0),
            token: TOKEN.to_string(),
            version: "0.0.0-d21-s1-test".to_string(),
            host_mode: HostMode::Normal,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: format!("inst-d21-s1-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_home.clone(),
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: None,
        };
        let server = spawn_server_with_isolated_discovery(config, home_dir, bin_dir, true)
            .await
            .expect("spawn server");

        let (status, proj_a) = http_json(
            server.port(),
            Method::POST,
            "/api/projects",
            Some(&format!("Bearer {TOKEN}")),
            None,
            None,
            Some(json!({ "name": "Allowed Project", "path": allowed_repo.to_string_lossy() })),
        )
        .await;
        assert!(
            status.is_success(),
            "create allowed project failed: {status} {proj_a}"
        );
        let allowed_project_id = proj_a["project"]["id"]
            .as_str()
            .or_else(|| proj_a["id"].as_str())
            .expect("allowed project id")
            .to_string();

        let (status, proj_b) = http_json(
            server.port(),
            Method::POST,
            "/api/projects",
            Some(&format!("Bearer {TOKEN}")),
            None,
            None,
            Some(json!({ "name": "Foreign Project", "path": foreign_repo.to_string_lossy() })),
        )
        .await;
        assert!(
            status.is_success(),
            "create foreign project failed: {status} {proj_b}"
        );
        let foreign_project_id = proj_b["project"]["id"]
            .as_str()
            .or_else(|| proj_b["id"].as_str())
            .expect("foreign project id")
            .to_string();

        let (status, sess_a) = http_json(
            server.port(),
            Method::POST,
            "/api/sessions",
            Some(&format!("Bearer {TOKEN}")),
            None,
            None,
            Some(json!({
                "projectId": allowed_project_id,
                "title": "Allowed Live Session",
                "provider": "claude"
            })),
        )
        .await;
        assert!(
            status.is_success(),
            "create allowed session failed: {status} {sess_a}"
        );
        let allowed_session_id = sess_a["session"]["id"]
            .as_str()
            .or_else(|| sess_a["id"].as_str())
            .expect("allowed session id")
            .to_string();

        let (status, sess_b) = http_json(
            server.port(),
            Method::POST,
            "/api/sessions",
            Some(&format!("Bearer {TOKEN}")),
            None,
            None,
            Some(json!({
                "projectId": foreign_project_id,
                "title": "Foreign Live Session",
                "provider": "claude"
            })),
        )
        .await;
        assert!(
            status.is_success(),
            "create foreign session failed: {status} {sess_b}"
        );
        let foreign_session_id = sess_b["session"]["id"]
            .as_str()
            .or_else(|| sess_b["id"].as_str())
            .expect("foreign session id")
            .to_string();

        Self {
            server,
            data_dir,
            lock_home,
            allowed_project_id,
            foreign_project_id,
            allowed_session_id,
            foreign_session_id,
        }
    }

    async fn spawn_tailscale_ingress(&self, host: &str) -> (u16, watch::Sender<bool>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .await
            .expect("bind tailscale ingress");
        let port = listener.local_addr().expect("addr").port();
        let (stop_tx, stop_rx) = watch::channel(false);
        let state = self.server.state();
        let ingress = IngressMode::TailscaleServe {
            host: host.to_string(),
        };
        tokio::spawn(serve_ingress_listener(
            listener,
            state,
            ingress,
            MAX_CONCURRENT_CONNECTIONS,
            stop_rx,
        ));
        (port, stop_tx)
    }

    fn issue_mobile_token(
        &self,
        label: &str,
        scope: &str,
        bound_host: &str,
        allowed_projects: Vec<String>,
    ) -> (String, String) {
        let qa_grant = if scope == "qa:node" {
            QaNodeGrantScope {
                node_id: Some("qa-node-d21".to_string()),
                project_ids: allowed_projects.clone(),
                platforms: vec!["android".to_string()],
            }
        } else {
            QaNodeGrantScope::default()
        };
        let issued = self
            .server
            .state()
            .batch2_state
            .issue_pair_code_with_qa_grant(
                bound_host.to_string(),
                "env-d21-test".to_string(),
                scope.to_string(),
                qa_grant,
            );
        let exchanged = self
            .server
            .state()
            .batch2_state
            .exchange_pair_code(PairExchangeInput {
                code: issued.code,
                device_name: label.to_string(),
                platform: Some("ios".to_string()),
                requested_scope: Some(scope.to_string()),
                env: Some("env-d21-test".to_string()),
                host: Some(bound_host.to_string()),
                biometric_public_key: None,
                node_id: (scope == "qa:node").then(|| "qa-node-d21".to_string()),
                requested_project_ids: Some(allowed_projects.clone()),
                requested_platforms: (scope == "qa:node").then(|| vec!["android".to_string()]),
            })
            .expect("exchange pair code");
        if scope != "qa:node" {
            assert!(
                self.server
                    .state()
                    .batch2_state
                    .set_mobile_session_allowed_projects(&exchanged.session_id, allowed_projects)
            );
        }
        (exchanged.session_token, exchanged.session_id)
    }

    async fn install_stub_live_tools(&self, label: &str) -> PathBuf {
        let dir = temp_dir(&format!("stubs-{label}"));
        let adb = dir.join("adb");
        write_executable(&adb, "#!/bin/sh\nexit 1\n");
        let xcrun = dir.join("xcrun");
        write_executable(
            &xcrun,
            "#!/bin/sh\nif [ \"$1\" = \"--find\" ]; then exit 0; fi\nif [ \"$2\" = \"list\" ]; then printf '{\"devices\":{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{\"udid\":\"12345678-1234-4234-8234-1234567890ab\",\"state\":\"Booted\",\"isAvailable\":true,\"deviceTypeIdentifier\":\"com.apple.CoreSimulator.SimDeviceType.iPhone-16\"}]}}'; exit 0; fi\nexit 1\n",
        );
        let idb = dir.join("idb");
        write_executable(&idb, "#!/bin/sh\nexit 1\n");
        let chrome = dir.join("chromium");
        write_executable(&chrome, "#!/bin/sh\nexec sleep 5\n");
        let bridges = &self.server.state().batch3_state.live_surface_bridges;
        bridges.set_test_tool_path("adb", Some(adb));
        bridges.set_test_tool_path("xcrun", Some(xcrun));
        bridges.set_test_tool_path("idb", Some(idb));
        self.server.set_test_live_browser_bin(Some(chrome)).await;
        dir
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(self.data_dir.parent().unwrap_or(&self.data_dir));
        let _ = fs::remove_dir_all(&self.lock_home);
    }
}

async fn http_json(
    port: u16,
    method: Method,
    path: &str,
    auth: Option<&str>,
    host_header: Option<&str>,
    extra_header: Option<(&str, &str)>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let host = host_header
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let bytes = body.map(|v| v.to_string().into_bytes()).unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", host);
    if let Some(auth_val) = auth {
        builder = builder.header("authorization", auth_val);
    }
    if let Some((name, val)) = extra_header {
        builder = builder.header(name, val);
    }
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    let parsed = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
    (status, parsed)
}

async fn ws_connect(
    port: u16,
    uri: &str,
    host_header: Option<&str>,
    auth_header: Option<&str>,
    origin_header: Option<&str>,
) -> Result<
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    (StatusCode, Value),
> {
    let url = format!("ws://127.0.0.1:{port}{uri}");
    let mut req = url.into_client_request().expect("client request");
    if let Some(host) = host_header {
        req.headers_mut()
            .insert("host", host.parse().expect("host header"));
    }
    if let Some(auth) = auth_header {
        req.headers_mut()
            .insert("authorization", auth.parse().expect("auth header"));
    }
    if let Some(origin) = origin_header {
        req.headers_mut()
            .insert("origin", origin.parse().expect("origin header"));
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => {
            let status = resp.status();
            let raw = resp.into_body().unwrap_or_default();
            let json_val = serde_json::from_slice(&raw)
                .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
            Err((status, json_val))
        }
        Err(err) => panic!("unexpected ws error: {err}"),
    }
}

async fn recv_text_json(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> Value {
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ws recv timeout")
        .expect("ws stream open")
        .expect("ws frame");
    match msg {
        Message::Text(txt) => serde_json::from_str(&txt).expect("valid json text frame"),
        other => panic!("expected text frame, got {other:?}"),
    }
}

async fn recv_binary(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> Vec<u8> {
    let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
        .await
        .expect("ws binary timeout")
        .expect("ws stream open")
        .expect("ws frame");
    match msg {
        Message::Binary(bytes) => bytes.to_vec(),
        other => panic!("expected binary frame, got {other:?}"),
    }
}

async fn assert_ws_closed(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) {
    let res = tokio::time::timeout(Duration::from_secs(2), ws.next()).await;
    assert!(
        matches!(
            res,
            Ok(None) | Ok(Some(Ok(Message::Close(_)))) | Ok(Some(Err(_)))
        ),
        "expected ws to close, got {res:?}"
    );
}

struct RecordingInputSink {
    actions: Arc<Mutex<Vec<(String, LiveSurfaceKind, String)>>>,
}

impl LiveSurfaceInputSink for RecordingInputSink {
    fn dispatch_input<'a>(
        &'a self,
        surface_id: &'a str,
        kind: LiveSurfaceKind,
        action: &'a LiveSurfaceInputAction,
    ) -> InputSinkFuture<'a> {
        let recorded = serde_json::to_string(action).unwrap_or_default();
        self.actions
            .lock()
            .expect("lock")
            .push((surface_id.to_owned(), kind, recorded));
        Box::pin(async { Ok(()) })
    }
}

#[tokio::test]
async fn rest_crud_fixture_shapes_and_ticket_cross_endpoint_rejection() {
    let h = TestHarness::start("rest-ticket").await;
    let _stubs = h.install_stub_live_tools("rest-ticket").await;
    let auth = format!("Bearer {TOKEN}");
    let rest_fixture: Value = serde_json::from_str(REST_AND_TICKET_FIXTURE).expect("fixture");

    let list_path = format!("/api/sessions/{}/live-surfaces", h.allowed_session_id);
    for case in rest_fixture["createValid"].as_array().expect("createValid") {
        let mut req = case["request"].clone();
        if case["name"].as_str() == Some("create_ios_mobile_single") {
            let (bad_status, bad_body) = http_json(
                h.server.port(),
                Method::POST,
                &list_path,
                Some(&auth),
                None,
                None,
                Some(req.clone()),
            )
            .await;
            assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_body}");
            req["targetId"] = json!("12345678-1234-4234-8234-1234567890ab");
        }
        let (status, body) = http_json(
            h.server.port(),
            Method::POST,
            &list_path,
            Some(&auth),
            None,
            None,
            Some(req),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::CREATED,
            "case={} body={body}",
            case["name"]
        );
        let summary: LiveSurfaceSummary = serde_json::from_value(body).expect("LiveSurfaceSummary");
        assert_eq!(summary.session_id, h.allowed_session_id);
        assert!(summary.can_control);
    }

    for case in rest_fixture["createInvalid"]
        .as_array()
        .expect("createInvalid")
    {
        let (status, body) = http_json(
            h.server.port(),
            Method::POST,
            &list_path,
            Some(&auth),
            None,
            None,
            Some(case["request"].clone()),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::BAD_REQUEST,
            "case={} body={body}",
            case["name"]
        );
        assert_eq!(
            body["error"]["code"].as_str(),
            Some(LIVE_SURFACE_ERROR_INVALID_INPUT)
        );
    }

    let (status, list_body) = http_json(
        h.server.port(),
        Method::GET,
        &list_path,
        Some(&auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let list: LiveSurfaceListResponse =
        serde_json::from_value(list_body).expect("LiveSurfaceListResponse");
    assert!(list.mobile_single_surface_enforced);
    assert_eq!(list.surfaces.len(), 4);

    let first_id = list.surfaces[0].surface_id.clone();
    let second_id = list.surfaces[1].surface_id.clone();
    let (status, got_body) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{first_id}"),
        Some(&auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let got: LiveSurfaceSummary = serde_json::from_value(got_body).expect("summary");
    assert_eq!(got.surface_id, first_id);

    let (status, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{first_id}/ticket"),
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ticket: LiveSurfaceTicketResponse =
        serde_json::from_value(ticket_body).expect("ticket dto");
    assert!(ticket.has_dedicated_scope());
    assert_eq!(ticket.ticket_scope, LIVE_SURFACE_TICKET_SCOPE);
    assert_eq!(ticket.ttl_secs, LIVE_SURFACE_DEFAULT_TICKET_TTL_SECS);
    assert_eq!(ticket.surface_id, first_id);
    assert!(ticket.can_control);
    assert_eq!(
        ticket.ws_path,
        format!("/ws/live-surface?surfaceId={first_id}")
    );

    let (status, general_ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/auth/ws-ticket",
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let general_ticket = general_ticket_body["ticket"]
        .as_str()
        .expect("general ticket");

    let (err_status, err_body) = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={first_id}&ticket={general_ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect_err("general ws ticket must be rejected on /ws/live-surface");
    assert_eq!(err_status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        err_body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_TICKET_INVALID)
    );

    let (err_status, _) = ws_connect(
        h.server.port(),
        &format!("/ws?ticket={}", ticket.ticket),
        None,
        None,
        None,
    )
    .await
    .expect_err("live_surface ticket must be rejected on /ws");
    assert_eq!(err_status, StatusCode::UNAUTHORIZED);

    let (err_status, _) = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={first_id}"),
        None,
        Some(&auth),
        None,
    )
    .await
    .expect_err("bare bearer without ticket must be rejected on /ws/live-surface");
    assert_eq!(err_status, StatusCode::UNAUTHORIZED);

    let (err_status, err_body) = ws_connect(
        h.server.port(),
        &format!(
            "/ws/live-surface?surfaceId={second_id}&ticket={}",
            ticket.ticket
        ),
        None,
        None,
        None,
    )
    .await
    .expect_err("ticket for wrong surface must be rejected");
    assert_eq!(err_status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        err_body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_TICKET_INVALID)
    );

    let mut ws = ws_connect(
        h.server.port(),
        &format!(
            "/ws/live-surface?surfaceId={first_id}&ticket={}",
            ticket.ticket
        ),
        None,
        None,
        None,
    )
    .await
    .expect("valid dedicated ticket still connects after rejected wrong-surface attempt");
    let ready_val = recv_text_json(&mut ws).await;
    let ready: LiveSurfaceServerMessage = serde_json::from_value(ready_val).expect("ready message");
    assert!(matches!(ready, LiveSurfaceServerMessage::Ready(_)));

    let (replay_status, replay_body) = ws_connect(
        h.server.port(),
        &format!(
            "/ws/live-surface?surfaceId={first_id}&ticket={}",
            ticket.ticket
        ),
        None,
        None,
        None,
    )
    .await
    .expect_err("replayed ticket must be rejected");
    assert_eq!(replay_status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        replay_body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_TICKET_INVALID)
    );

    let (status, deleted) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{first_id}"),
        Some(&auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(deleted["deleted"].as_bool(), Some(true));

    let ended_val = recv_text_json(&mut ws).await;
    let ended: LiveSurfaceServerMessage = serde_json::from_value(ended_val).expect("ended");
    assert!(matches!(ended, LiveSurfaceServerMessage::Ended(_)));

    let (status, missing_body) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{first_id}"),
        Some(&auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(
        missing_body["error"]["code"].as_str(),
        Some("live_surface_not_found")
    );

    match ws_connect(
        h.server.port(),
        &format!("/ws/browser?sessionId={}", h.allowed_session_id),
        None,
        Some(&auth),
        None,
    )
    .await
    {
        Ok(mut browser_ws) => {
            let legacy_state = recv_text_json(&mut browser_ws).await;
            assert_eq!(legacy_state["type"].as_str(), Some("state"));
            assert_eq!(legacy_state["open"].as_bool(), Some(false));
            assert!(
                legacy_state
                    .get("viewerId")
                    .and_then(Value::as_str)
                    .is_some()
            );
        }
        Err((status, _)) => {
            assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
        }
    }

    h.shutdown().await;
}

#[tokio::test]
async fn ws_binary_afls_frames_pacer_control_lease_validation_and_forced_pause_locks() {
    let h = TestHarness::start("ws-protocol").await;
    let _stubs = h.install_stub_live_tools("ws-protocol").await;
    let auth = format!("Bearer {TOKEN}");
    let ws_fixture: Value = serde_json::from_str(WS_CONTROL_FIXTURE).expect("fixture");

    let recorded = Arc::new(Mutex::new(Vec::new()));
    h.server
        .state()
        .batch3_state
        .live_surfaces
        .set_input_sink(Some(Arc::new(RecordingInputSink {
            actions: Arc::clone(&recorded),
        })));

    let (status, created_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-pixel-10",
            "viewerMode": "docked",
            "maxFps": 15
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let surface_id = created_val["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (_, t1_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let t1 = t1_val["ticket"].as_str().expect("t1").to_string();
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={t1}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws connect");
    let ready = recv_text_json(&mut ws).await;
    assert_eq!(ready["type"].as_str(), Some("ready"));
    assert_eq!(ready["maxInFlightFrames"].as_u64(), Some(1));
    assert_eq!(ready["controlEpoch"].as_u64(), Some(1));

    let slot = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&surface_id)
        .expect("slot");

    let mk_hdr = |generation: u64, seq: u64| LiveSurfaceFrameHeader {
        version: LIVE_SURFACE_FRAME_VERSION,
        codec: LiveSurfaceFrameCodec::Jpeg,
        rotation_deg: 0,
        generation,
        frame_seq: seq,
        timestamp_ms: 1798296720000 + seq,
        width: 1080,
        height: 2400,
    };
    slot.publish_frame(mk_hdr(1, 1), vec![0xff, 0xd8, 0x01, 0xff, 0xd9])
        .expect("frame 1");
    let (geom, raw_f1) = recv_geometry_and_binary(&mut ws).await;
    assert_eq!(geom["type"].as_str(), Some("geometry"));
    assert_eq!(geom["geometry"]["width"].as_u64(), Some(1080));
    let (h1, p1) = decode_live_surface_frame(&raw_f1).expect("decode AFLS frame 1");
    assert_eq!(h1.frame_seq, 1);
    assert_eq!(h1.codec, LiveSurfaceFrameCodec::Jpeg);
    assert_eq!(p1, &[0xff, 0xd8, 0x01, 0xff, 0xd9]);

    slot.publish_frame(mk_hdr(1, 2), vec![0xff, 0xd8, 0x02, 0xff, 0xd9])
        .expect("frame 2");
    slot.publish_frame(mk_hdr(1, 3), vec![0xff, 0xd8, 0x03, 0xff, 0xd9])
        .expect("frame 3");

    ws.send(Message::Text(
        json!({ "type": "frame.ack", "generation": 1, "frameSeq": 99 })
            .to_string()
            .into(),
    ))
    .await
    .expect("stale ack");
    ws.send(Message::Text(
        json!({ "type": "frame.ack", "generation": 1, "frameSeq": 1, "droppedSinceLast": 1 })
            .to_string()
            .into(),
    ))
    .await
    .expect("valid ack");
    let raw_f3 = recv_binary(&mut ws).await;
    let (h3, p3) = decode_live_surface_frame(&raw_f3).expect("decode AFLS frame 3");
    assert_eq!(h3.frame_seq, 3);
    assert_eq!(p3, &[0xff, 0xd8, 0x03, 0xff, 0xd9]);

    ws.send(Message::Text(
        json!({ "type": "control.claim", "requestId": "req-1", "expectedEpoch": 1 })
            .to_string()
            .into(),
    ))
    .await
    .expect("claim");
    let claimed = recv_text_json(&mut ws).await;
    assert_eq!(claimed["type"].as_str(), Some("control.changed"));
    assert_eq!(claimed["controlEpoch"].as_u64(), Some(2));
    assert_eq!(claimed["previousEpoch"].as_u64(), Some(1));
    assert_eq!(claimed["controlOwner"].as_str(), Some("user"));

    for case in ws_fixture["clientMessagesInvalidSyntax"]
        .as_array()
        .expect("invalid syntax")
    {
        ws.send(Message::Text(case["message"].to_string().into()))
            .await
            .expect("send bad syntax");
        let err = recv_text_json(&mut ws).await;
        assert_eq!(err["type"].as_str(), Some("error"), "case={}", case["name"]);
        assert_eq!(
            err["code"].as_str(),
            Some(LIVE_SURFACE_ERROR_INVALID_INPUT),
            "case={}",
            case["name"]
        );
    }

    for case in ws_fixture["clientInputsInvalidValidation"]
        .as_array()
        .expect("invalid validation")
    {
        ws.send(Message::Text(case["message"].to_string().into()))
            .await
            .expect("send bad input");
        let err = recv_text_json(&mut ws).await;
        assert_eq!(err["type"].as_str(), Some("error"), "case={}", case["name"]);
    }

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "inp-stale",
            "controlEpoch": 1,
            "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send stale input");
    let stale_err = recv_text_json(&mut ws).await;
    assert_eq!(
        stale_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_STALE_CONTROL_EPOCH)
    );

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "inp-ok",
            "controlEpoch": 2,
            "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send valid input");
    let ack = recv_text_json(&mut ws).await;
    assert_eq!(ack["type"].as_str(), Some("input.ack"));
    assert_eq!(ack["inputId"].as_str(), Some("inp-ok"));
    assert_eq!(ack["accepted"].as_bool(), Some(true));
    assert_eq!(recorded.lock().expect("lock").len(), 1);

    let (_, t2_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let t2 = t2_val["ticket"].as_str().expect("t2").to_string();
    let mut ws2 = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={t2}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws2 connect");
    let _ = recv_text_json(&mut ws2).await;
    ws2.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "inp-not-held",
            "controlEpoch": 2,
            "action": { "kind": "key", "key": "home" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send non-owner input");
    let not_held = recv_text_json(&mut ws2).await;
    assert_eq!(
        not_held["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_CONTROL_NOT_HELD)
    );

    slot.publish_frame(mk_hdr(1, 4), vec![0xff, 0xd8, 0x04, 0xff, 0xd9])
        .expect("pre-redaction queued frame");
    tokio::time::sleep(Duration::from_millis(20)).await;
    h.server
        .state()
        .batch3_state
        .live_surfaces
        .redact_sensitive_screen(&surface_id, "Authentication screen active.")
        .expect("redact");
    let state_ev = recv_text_json(&mut ws).await;
    assert_eq!(state_ev["type"].as_str(), Some("state"));
    assert_eq!(state_ev["state"].as_str(), Some("paused"));
    assert_eq!(
        state_ev["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
    );

    for bypass in [
        json!({ "type": "frame.ack", "generation": 1, "frameSeq": 3 }),
        json!({ "type": "resume" }),
        json!({ "type": "watch", "surfaceId": surface_id }),
    ] {
        ws.send(Message::Text(bypass.to_string().into()))
            .await
            .expect("send bypass attempt");
        if bypass["type"].as_str() != Some("frame.ack") {
            let err = recv_text_json(&mut ws).await;
            assert_eq!(err["type"].as_str(), Some("error"));
            assert_eq!(
                err["code"].as_str(),
                Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
            );
        }
    }
    assert_eq!(slot.current_state(), LiveSurfaceState::Paused);

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "inp-sensitive",
            "controlEpoch": 2,
            "action": { "kind": "key", "key": "enter" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("input during redaction");
    let redaction_err = recv_text_json(&mut ws).await;
    assert_eq!(
        redaction_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
    );

    h.server
        .state()
        .batch3_state
        .live_surfaces
        .clear_server_forced_pause(&surface_id)
        .expect("clear redaction");
    let live_ev = recv_text_json(&mut ws).await;
    assert_eq!(live_ev["type"].as_str(), Some("state"));
    assert_eq!(live_ev["state"].as_str(), Some("live"));

    h.server
        .state()
        .batch3_state
        .live_surfaces
        .pause_for_device_lock(&surface_id, "Device is locked.")
        .expect("lock");
    let lock_ev = recv_text_json(&mut ws).await;
    assert_eq!(
        lock_ev["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED)
    );
    ws.send(Message::Text(
        json!({ "type": "resume" }).to_string().into(),
    ))
    .await
    .expect("resume while locked");
    let lock_err = recv_text_json(&mut ws).await;
    assert_eq!(
        lock_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_DEVICE_LOCKED)
    );
    assert_eq!(slot.current_state(), LiveSurfaceState::Paused);

    ws.send(Message::Text(
        json!({ "type": "close", "reason": "done" })
            .to_string()
            .into(),
    ))
    .await
    .expect("close ws");
    loop {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws2.next())
            .await
            .expect("ws2 recv timeout")
            .expect("ws2 open")
            .expect("ws2 frame");
        let Message::Text(txt) = msg else {
            continue;
        };
        let ev: Value = serde_json::from_str(&txt).expect("valid json");
        if ev["type"].as_str() == Some("control.changed") {
            assert_eq!(ev["controlOwner"].as_str(), Some("none"));
            break;
        }
    }

    h.shutdown().await;
}

#[tokio::test]
async fn mobile_readonly_forbidden_matrix_project_scope_shrink_revocation_and_qa_node_denial() {
    let h = TestHarness::start("auth-matrix").await;
    let _stubs = h.install_stub_live_tools("auth-matrix").await;
    let access_fixture: Value = serde_json::from_str(ACCESS_AND_CAPS_FIXTURE).expect("fixture");
    let expected_forbidden_msg =
        access_fixture["mobileReadonlyControlForbiddenResponse"]["body"]["error"]["message"]
            .as_str()
            .expect("fixture message");
    assert_eq!(
        expected_forbidden_msg,
        LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE
    );

    let owner_auth = format!("Bearer {TOKEN}");
    let (status, allowed_surface) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "android", "targetId": "avd-auth-1", "viewerMode": "docked" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let allowed_surface_id = allowed_surface["surfaceId"]
        .as_str()
        .expect("allowed surfaceId")
        .to_string();

    let (status, foreign_surface) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "ios", "targetId": "12345678-1234-4234-8234-1234567890ac", "viewerMode": "pip" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let foreign_surface_id = foreign_surface["surfaceId"]
        .as_str()
        .expect("foreign surfaceId")
        .to_string();

    let tailnet_host = "desk-d21.tailnet.ts.net";
    let (ts_port, ts_stop) = h.spawn_tailscale_ingress(tailnet_host).await;

    let (ro_token, ro_session_id) = h.issue_mobile_token(
        "Readonly Phone",
        "mobile:readonly",
        tailnet_host,
        vec![h.allowed_project_id.clone()],
    );
    let ro_auth = format!("Bearer {ro_token}");

    let (std_token, std_session_id) = h.issue_mobile_token(
        "Standard Phone",
        "mobile:standard",
        tailnet_host,
        vec![h.allowed_project_id.clone()],
    );
    let std_auth = format!("Bearer {std_token}");

    let (qa_token, _) = h.issue_mobile_token(
        "QA Node",
        "qa:node",
        tailnet_host,
        vec![h.allowed_project_id.clone(), h.foreign_project_id.clone()],
    );
    let qa_auth = format!("Bearer {qa_token}");

    let (status, list_body) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "body={list_body}");
    assert_eq!(
        list_body["surfaces"][0]["canControl"].as_bool(),
        Some(false)
    );

    let (status, _) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/live-surfaces/{foreign_surface_id}"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    assert_eq!(
        body["error"]["message"].as_str(),
        Some(expected_forbidden_msg)
    );

    let (status, body) = http_json(
        ts_port,
        Method::DELETE,
        &format!("/api/live-surfaces/{allowed_surface_id}"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(
        body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    assert_eq!(
        body["error"]["message"].as_str(),
        Some(expected_forbidden_msg)
    );

    let (status, _) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{foreign_surface_id}/ticket"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, ticket_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{allowed_surface_id}/ticket"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "ticket_val={ticket_val}");
    assert_eq!(ticket_val["canControl"].as_bool(), Some(false));
    let ro_ticket = ticket_val["ticket"]
        .as_str()
        .expect("ro ticket")
        .to_string();

    let (cross_status, cross_body) = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={allowed_surface_id}&ticket={ro_ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect_err("tailscale ticket must be rejected on Local ingress");
    assert_eq!(cross_status, StatusCode::UNAUTHORIZED);
    assert_eq!(
        cross_body["error"]["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_TICKET_INVALID)
    );

    let mut ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={allowed_surface_id}&ticket={ro_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("readonly ws connects on matching TailscaleServe after rejected Local attempt");
    let ready = recv_text_json(&mut ws).await;
    assert_eq!(ready["type"].as_str(), Some("ready"));
    assert_eq!(ready["canControl"].as_bool(), Some(false));

    for payload in [
        json!({ "type": "control.claim", "requestId": "ro-claim", "expectedEpoch": 1 }),
        json!({ "type": "control.release", "controlEpoch": 1 }),
        json!({
            "type": "input",
            "inputId": "ro-inp",
            "controlEpoch": 1,
            "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
        }),
    ] {
        ws.send(Message::Text(payload.to_string().into()))
            .await
            .expect("send ro mutation");
        let err = recv_text_json(&mut ws).await;
        assert_eq!(err["type"].as_str(), Some("error"));
        assert_eq!(err["code"].as_str(), Some(LIVE_SURFACE_ERROR_FORBIDDEN));
        assert_eq!(err["message"].as_str(), Some(expected_forbidden_msg));
    }

    h.server
        .state()
        .batch3_state
        .live_surfaces
        .redact_sensitive_screen(&allowed_surface_id, "Password prompt visible.")
        .expect("redact");
    let _ = recv_text_json(&mut ws).await;
    ws.send(Message::Text(
        json!({ "type": "resume" }).to_string().into(),
    ))
    .await
    .expect("readonly resume");
    let ro_resume_err = recv_text_json(&mut ws).await;
    assert_eq!(
        ro_resume_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
    );
    h.server
        .state()
        .batch3_state
        .live_surfaces
        .clear_server_forced_pause(&allowed_surface_id)
        .expect("clear");
    let _ = recv_text_json(&mut ws).await;

    let (_, unused_ro_ticket_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{allowed_surface_id}/ticket"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let unused_ro_ticket = unused_ro_ticket_val["ticket"]
        .as_str()
        .expect("unused ticket");

    assert!(h.server.state().batch2_state.revoke_device(&ro_session_id));
    let revoked_ev = recv_text_json(&mut ws).await;
    assert_eq!(revoked_ev["type"].as_str(), Some("error"));
    assert_eq!(revoked_ev["code"].as_str(), Some("unauthorized"));
    assert_ws_closed(&mut ws).await;

    let (revoked_status, _) = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={allowed_surface_id}&ticket={unused_ro_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect_err("revoked device ticket must be purged and rejected");
    assert_eq!(revoked_status, StatusCode::UNAUTHORIZED);

    let (status, std_ticket_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{allowed_surface_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(std_ticket_val["canControl"].as_bool(), Some(true));
    let std_ticket = std_ticket_val["ticket"].as_str().expect("std ticket");

    let mut std_ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={allowed_surface_id}&ticket={std_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("std ws connects");
    let _ = recv_text_json(&mut std_ws).await;

    assert!(
        h.server
            .state()
            .batch2_state
            .set_mobile_session_allowed_projects(
                &std_session_id,
                vec![h.foreign_project_id.clone()]
            )
    );
    let shrink_ev = recv_text_json(&mut std_ws).await;
    assert_eq!(shrink_ev["type"].as_str(), Some("error"));
    assert_eq!(
        shrink_ev["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    assert_ws_closed(&mut std_ws).await;

    let (status, _) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/live-surfaces/{allowed_surface_id}"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    for (method, path) in [
        (
            Method::GET,
            format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        ),
        (
            Method::POST,
            format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        ),
        (
            Method::GET,
            format!("/api/live-surfaces/{allowed_surface_id}"),
        ),
        (
            Method::POST,
            format!("/api/live-surfaces/{allowed_surface_id}/ticket"),
        ),
        (
            Method::DELETE,
            format!("/api/live-surfaces/{allowed_surface_id}"),
        ),
    ] {
        let (status, _) = http_json(
            ts_port,
            method,
            &path,
            Some(&qa_auth),
            Some(tailnet_host),
            None,
            Some(json!({ "kind": "android" })),
        )
        .await;
        assert_eq!(
            status,
            StatusCode::FORBIDDEN,
            "qa:node must be denied on {path}"
        );
    }

    let _ = ts_stop.send(true);
    h.shutdown().await;
}

#[tokio::test]
async fn ingress_binding_and_ssh_attach_origin_are_enforced_without_burning_tickets() {
    let h = TestHarness::start("ingress-bind").await;
    let _stubs = h.install_stub_live_tools("ingress-bind").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (status, local_ticket_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let local_ticket = local_ticket_val["ticket"].as_str().expect("local ticket");

    let tailnet_host = "bind-check.tailnet.ts.net";
    let (ts_port, ts_stop) = h.spawn_tailscale_ingress(tailnet_host).await;
    let (ts_status, _) = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={local_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect_err("Local ticket must be rejected on TailscaleServe");
    assert_eq!(ts_status, StatusCode::UNAUTHORIZED);

    let attach_port = h
        .server
        .state()
        .ssh_attach
        .bound_port()
        .expect("attach port");
    let attach_origin = "http://127.0.0.1:4173";
    let issued_attach = h
        .server
        .state()
        .ssh_attach
        .issue_code(HostMode::Normal, Some("Mac GPUI".to_owned()), Some(60))
        .expect("issue attach code");
    let exchanged = h
        .server
        .state()
        .ssh_attach
        .exchange_code(af_desk_server::ssh_attach::DeviceExchangeInput {
            code: &issued_attach.code,
            device_label: Some("Mac GPUI"),
            instance_id: None,
            origin: Some(attach_origin),
            peer_key: Some("127.0.0.1"),
        })
        .expect("exchange device code");
    let cookie_header = exchanged
        .set_cookie
        .split(';')
        .next()
        .expect("cookie pair")
        .to_owned();

    let (missing_origin_status, missing_origin_body) = ws_connect(
        attach_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={local_ticket}"),
        Some(&format!("127.0.0.1:{attach_port}")),
        None,
        None,
    )
    .await
    .expect_err("ssh_attach /ws/live-surface without Origin must be 403 forbidden_origin");
    assert_eq!(missing_origin_status, StatusCode::FORBIDDEN);
    assert_eq!(
        missing_origin_body["error"]["code"].as_str(),
        Some("forbidden_origin")
    );

    let (ssh_wrong_ticket_status, _) = ws_connect(
        attach_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={local_ticket}"),
        Some(&format!("127.0.0.1:{attach_port}")),
        None,
        Some(attach_origin),
    )
    .await
    .expect_err("Local ticket must be rejected on SshAttach");
    assert_eq!(ssh_wrong_ticket_status, StatusCode::UNAUTHORIZED);

    let mut local_ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={local_ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("Local ticket must remain unconsumed after cross-ingress rejections");
    assert_eq!(
        recv_text_json(&mut local_ws).await["type"].as_str(),
        Some("ready")
    );

    let (missing_origin_ticket_status, _) = http_json(
        attach_port,
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        None,
        Some(&format!("127.0.0.1:{attach_port}")),
        Some(("cookie", &cookie_header)),
        None,
    )
    .await;
    assert_eq!(missing_origin_ticket_status, StatusCode::FORBIDDEN);

    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, attach_port))
        .await
        .expect("connect attach");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::POST)
        .uri(format!("/api/live-surfaces/{surface_id}/ticket"))
        .header("host", format!("127.0.0.1:{attach_port}"))
        .header("origin", attach_origin)
        .header("cookie", &cookie_header)
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from_static(b"{}")))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    assert_eq!(resp.status(), StatusCode::OK);
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    let ssh_ticket_body: Value = serde_json::from_slice(&raw).expect("json");
    let ssh_ticket = ssh_ticket_body["ticket"].as_str().expect("ssh ticket");

    let (bad_origin_status, _) = ws_connect(
        attach_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ssh_ticket}"),
        Some(&format!("127.0.0.1:{attach_port}")),
        None,
        Some("http://127.0.0.1:9999"),
    )
    .await
    .expect_err("ssh_attach ticket must reject mismatched Origin");
    assert_eq!(bad_origin_status, StatusCode::UNAUTHORIZED);

    let (ssh_on_local_status, _) = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ssh_ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect_err("ssh_attach ticket must be rejected on Local ingress");
    assert_eq!(ssh_on_local_status, StatusCode::UNAUTHORIZED);

    let mut ssh_ws = ws_connect(
        attach_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ssh_ticket}"),
        Some(&format!("127.0.0.1:{attach_port}")),
        None,
        Some(attach_origin),
    )
    .await
    .expect("ssh_attach ticket connects with exact bound_origin");
    assert_eq!(
        recv_text_json(&mut ssh_ws).await["type"].as_str(),
        Some("ready")
    );

    let _ = ts_stop.send(true);
    h.shutdown().await;
}

#[tokio::test]
async fn mobile_single_enforced_on_docked_surfaces_reconnect_idle_gen_and_frame_flood_safety() {
    let mgr = Arc::new(LiveSurfaceSessionManager::with_timeouts(
        Duration::from_millis(80),
        Duration::from_secs(30),
    ));
    let s1 = mgr
        .create_surface(
            "sess-1",
            serde_json::from_value(json!({
                "kind": "android",
                "targetId": "avd-1",
                "viewerMode": "docked"
            }))
            .expect("req1"),
            true,
        )
        .expect("s1");
    let s2 = mgr
        .create_surface(
            "sess-1",
            serde_json::from_value(json!({
                "kind": "ios",
                "targetId": "sim-1",
                "viewerMode": "pip"
            }))
            .expect("req2"),
            true,
        )
        .expect("s2");
    let slot1 = mgr.get_slot(&s1.surface_id).expect("slot1");
    let slot2 = mgr.get_slot(&s2.surface_id).expect("slot2");

    let mut v1 = mgr
        .register_viewer(
            &slot1,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::Docked,
            Some(15),
            Some("mob-sess-1".to_owned()),
        )
        .expect("v1");
    assert_eq!(v1.viewer_mode, LiveSurfaceViewerMode::MobileSingle);
    mgr.update_viewer_mode(
        &slot1,
        &mut v1,
        LiveSurfaceViewerMode::Pip,
        Some("mob-sess-1".to_owned()),
    );
    assert_eq!(v1.viewer_mode, LiveSurfaceViewerMode::MobileSingle);

    let mut rx1 = slot1.subscribe_control();
    let v1_reconnect = mgr
        .register_viewer(
            &slot1,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::Docked,
            Some(15),
            Some("mob-sess-1".to_owned()),
        )
        .expect("same surface reconnect");
    assert_eq!(slot1.current_state(), LiveSurfaceState::Live);
    let evicted = tokio::time::timeout(Duration::from_secs(1), rx1.recv())
        .await
        .expect("evict")
        .expect("ev");
    assert!(matches!(
        evicted,
        LiveSurfaceBroadcast::ViewerReplaced { viewer_id, .. } if viewer_id == v1.viewer_id
    ));

    let v2 = mgr
        .register_viewer(
            &slot2,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::Pip,
            Some(15),
            Some("mob-sess-1".to_owned()),
        )
        .expect("switch to s2");
    assert_eq!(slot1.current_state(), LiveSurfaceState::Paused);
    assert_eq!(slot2.current_state(), LiveSurfaceState::Live);

    let v1_back = mgr
        .register_viewer(
            &slot1,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::Docked,
            Some(15),
            Some("mob-sess-1".to_owned()),
        )
        .expect("switch back to s1");
    assert_eq!(slot1.current_state(), LiveSurfaceState::Live);
    assert_eq!(slot2.current_state(), LiveSurfaceState::Paused);

    let _ = v1_reconnect;
    let _ = v2;
    let mut rx1_idle = slot1.subscribe_control();
    mgr.unregister_viewer(&slot1, &v1_back.viewer_id);
    tokio::time::sleep(Duration::from_millis(30)).await;
    let v1_fast = mgr
        .register_viewer(
            &slot1,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::MobileSingle,
            Some(15),
            Some("mob-sess-1".to_owned()),
        )
        .expect("fast reconnect cancels idle timer");
    tokio::time::sleep(Duration::from_millis(120)).await;
    assert_eq!(slot1.current_state(), LiveSurfaceState::Live);
    assert!(mgr.get_slot(&s1.surface_id).is_some());

    mgr.unregister_viewer(&slot1, &v1_fast.viewer_id);
    let shutdown_ev = tokio::time::timeout(Duration::from_secs(2), rx1_idle.recv())
        .await
        .expect("idle shutdown")
        .expect("ev");
    assert!(matches!(
        shutdown_ev,
        LiveSurfaceBroadcast::Shutdown { reason_code, .. } if reason_code == "idle_timeout"
    ));
    assert!(mgr.get_slot(&s1.surface_id).is_none());

    let s3 = mgr
        .create_surface(
            "sess-1",
            serde_json::from_value(json!({ "kind": "chrome" })).expect("req3"),
            true,
        )
        .expect("s3");
    let slot3 = mgr.get_slot(&s3.surface_id).expect("slot3");
    let mut rx3 = slot3.subscribe_control();
    for seq in 1..=200 {
        slot3
            .publish_frame(
                LiveSurfaceFrameHeader {
                    version: LIVE_SURFACE_FRAME_VERSION,
                    codec: LiveSurfaceFrameCodec::Jpeg,
                    rotation_deg: 0,
                    generation: 1,
                    frame_seq: seq,
                    timestamp_ms: 1798296720000 + seq,
                    width: 1280,
                    height: 720,
                },
                vec![0xff, 0xd8, (seq & 0xff) as u8, 0xff, 0xd9],
            )
            .expect("publish flood");
    }
    mgr.redact_sensitive_screen(&s3.surface_id, "Auth wall")
        .expect("redact");
    mgr.shutdown().await;
    let mut saw_redact = false;
    let mut saw_shutdown = false;
    while let Ok(Ok(ev)) = tokio::time::timeout(Duration::from_millis(500), rx3.recv()).await {
        match ev {
            LiveSurfaceBroadcast::Event(LiveSurfaceServerMessage::State(st))
                if st.reason_code.as_deref() == Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN) =>
            {
                saw_redact = true;
            }
            LiveSurfaceBroadcast::Shutdown { reason_code, .. }
                if reason_code == "server_shutdown" =>
            {
                saw_shutdown = true;
                break;
            }
            _ => {}
        }
    }
    assert!(saw_redact, "frame flood must never drop redaction state");
    assert!(saw_shutdown, "frame flood must never drop shutdown event");
}

#[tokio::test]
async fn client_pause_rejects_server_forced_reasons_and_redaction_join_resumes_automatically() {
    let h = TestHarness::start("r3-regressions").await;
    let _stubs = h.install_stub_live_tools("r3-regressions").await;
    let auth = format!("Bearer {TOKEN}");

    let (status, created_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-pixel-10",
            "viewerMode": "docked",
            "maxFps": 15
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let surface_id = created_val["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (_, t1_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let t1 = t1_val["ticket"].as_str().expect("t1").to_string();
    let mut ws1 = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={t1}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws1 connect");
    let ready1 = recv_text_json(&mut ws1).await;
    assert_eq!(ready1["type"].as_str(), Some("ready"));
    let slot = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&surface_id)
        .expect("slot");
    let _ = slot.transition_state(LiveSurfaceState::Live, None, None, None, false);
    let _ = recv_text_json(&mut ws1).await;

    let slot = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&surface_id)
        .expect("slot");

    for forged_reason in ["sensitive_screen", "device_locked", "unknown_reason"] {
        ws1.send(Message::Text(
            json!({ "type": "pause", "reason": forged_reason })
                .to_string()
                .into(),
        ))
        .await
        .expect("send forged pause");
        let err = recv_text_json(&mut ws1).await;
        assert_eq!(err["type"].as_str(), Some("error"));
        assert_eq!(
            err["code"].as_str(),
            Some(LIVE_SURFACE_ERROR_INVALID_INPUT),
            "forged reason={forged_reason} err={err}"
        );
        assert_eq!(slot.current_state(), LiveSurfaceState::Live);
    }

    h.server
        .state()
        .batch3_state
        .live_surfaces
        .redact_sensitive_screen(&surface_id, "Authentication screen active.")
        .expect("redact");
    let redact_ev = recv_text_json(&mut ws1).await;
    assert_eq!(redact_ev["type"].as_str(), Some("state"));
    assert_eq!(
        redact_ev["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN)
    );

    let (_, t2_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let t2 = t2_val["ticket"].as_str().expect("t2").to_string();
    let mut ws2 = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={t2}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws2 connect while redacted");
    let ready2 = recv_text_json(&mut ws2).await;
    assert_eq!(ready2["type"].as_str(), Some("ready"));
    assert_eq!(ready2["state"].as_str(), Some("paused"));

    let (_, summary_val) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surface_id}"),
        Some(&auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(summary_val["activeViewers"].as_u64(), Some(2));

    let no_frame = tokio::time::timeout(Duration::from_millis(120), ws2.next()).await;
    assert!(
        no_frame.is_err(),
        "viewer joining during redaction must not receive frames"
    );

    h.server
        .state()
        .batch3_state
        .live_surfaces
        .clear_server_forced_pause(&surface_id)
        .expect("clear redaction");
    let live2 = recv_text_json(&mut ws2).await;
    assert_eq!(live2["type"].as_str(), Some("state"));
    assert_eq!(live2["state"].as_str(), Some("live"));
    let live_gen = live2["generation"].as_u64().expect("live generation");

    slot.publish_frame(
        LiveSurfaceFrameHeader {
            version: LIVE_SURFACE_FRAME_VERSION,
            codec: LiveSurfaceFrameCodec::Jpeg,
            rotation_deg: 0,
            generation: live_gen,
            frame_seq: 1,
            timestamp_ms: 1798296720500,
            width: 1080,
            height: 2400,
        },
        vec![0xff, 0xd8, 0x0a, 0xff, 0xd9],
    )
    .expect("publish post-redaction frame");

    let mut saw_binary = false;
    for _ in 0..3 {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws2.next())
            .await
            .expect("ws2 recv timeout")
            .expect("ws2 open")
            .expect("ws2 frame");
        if let Message::Binary(bytes) = msg {
            let (hdr, payload) = decode_live_surface_frame(&bytes).expect("decode AFLS frame");
            assert_eq!(hdr.generation, live_gen);
            assert_eq!(hdr.frame_seq, 1);
            assert_eq!(payload, &[0xff, 0xd8, 0x0a, 0xff, 0xd9]);
            saw_binary = true;
            break;
        }
    }
    assert!(
        saw_binary,
        "viewer connected during redaction must receive frames after clear without client resume"
    );

    h.shutdown().await;
}

async fn recv_geometry_and_binary(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
) -> (Value, Vec<u8>) {
    let mut geometry = None;
    let mut frame = None;
    while geometry.is_none() || frame.is_none() {
        let msg = tokio::time::timeout(Duration::from_secs(3), ws.next())
            .await
            .expect("ws recv timeout")
            .expect("ws stream open")
            .expect("ws frame");
        match msg {
            Message::Text(txt) => {
                let parsed: Value = serde_json::from_str(&txt).expect("valid json text frame");
                if parsed["type"].as_str() == Some("geometry") {
                    geometry = Some(parsed);
                } else if parsed["type"].as_str() == Some("state")
                    && parsed["state"].as_str() == Some("live")
                {
                    continue;
                } else {
                    panic!("unexpected text frame while awaiting geometry: {parsed}");
                }
            }
            Message::Binary(bytes) => frame = Some(bytes.to_vec()),
            other => panic!("expected geometry text or binary frame, got {other:?}"),
        }
    }
    (geometry.expect("geometry"), frame.expect("binary frame"))
}

async fn recv_error_code(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    expected_code: &str,
) -> Value {
    for _ in 0..8 {
        let ev = recv_text_json(ws).await;
        if ev["type"].as_str() == Some("error") && ev["code"].as_str() == Some(expected_code) {
            return ev;
        }
    }
    panic!("did not receive error event with code={expected_code}");
}

async fn recv_control_changed_owner(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    expected_owner: &str,
) -> Value {
    for _ in 0..8 {
        let ev = recv_text_json(ws).await;
        if ev["type"].as_str() == Some("control.changed")
            && ev["controlOwner"].as_str() == Some(expected_owner)
        {
            return ev;
        }
    }
    panic!("did not receive control.changed with controlOwner={expected_owner}");
}

#[tokio::test]
async fn d21_s2_mobile_auth_scope_oracle_revocation_and_one_device_open_e2e() {
    let h = TestHarness::start("d21-s2").await;
    let _stubs = h.install_stub_live_tools("d21-s2").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tailnet_host = "d21-s2.tailnet.ts.net";
    let (ts_port, ts_stop) = h.spawn_tailscale_ingress(tailnet_host).await;

    let recorded = Arc::new(Mutex::new(Vec::new()));
    h.server
        .state()
        .batch3_state
        .live_surfaces
        .set_input_sink(Some(Arc::new(RecordingInputSink {
            actions: Arc::clone(&recorded),
        })));

    let (status, s1_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "android", "targetId": "avd-s2-1", "viewerMode": "docked" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let s1_id = s1_val["surfaceId"].as_str().expect("s1").to_string();

    let (status, s2_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "chrome", "viewerMode": "docked" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let s2_id = s2_val["surfaceId"].as_str().expect("s2").to_string();

    let (status, foreign_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "ios", "targetId": "12345678-1234-4234-8234-1234567890ad", "viewerMode": "pip" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    let foreign_id = foreign_val["surfaceId"]
        .as_str()
        .expect("foreign")
        .to_string();

    let (ro_token, _) = h.issue_mobile_token(
        "Readonly Viewer",
        "mobile:readonly",
        tailnet_host,
        vec![h.allowed_project_id.clone()],
    );
    let ro_auth = format!("Bearer {ro_token}");

    let (status, ro_ticket_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s1_id}/ticket"),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let ro_ticket = ro_ticket_val["ticket"].as_str().expect("ro ticket");
    let mut ro_ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={s1_id}&ticket={ro_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("ro ws connects");
    let ro_ready = recv_text_json(&mut ro_ws).await;
    assert_eq!(ro_ready["canControl"].as_bool(), Some(false));

    let slot1 = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&s1_id)
        .expect("slot1");
    slot1
        .publish_frame(
            LiveSurfaceFrameHeader {
                version: LIVE_SURFACE_FRAME_VERSION,
                codec: LiveSurfaceFrameCodec::Jpeg,
                rotation_deg: 0,
                generation: 1,
                frame_seq: 1,
                timestamp_ms: 1798296721000,
                width: 1080,
                height: 2400,
            },
            vec![0xff, 0xd8, 0x42, 0xff, 0xd9],
        )
        .expect("publish frame to s1");
    let (geom, ro_frame) = recv_geometry_and_binary(&mut ro_ws).await;
    assert_eq!(geom["type"].as_str(), Some("geometry"));
    let (hdr, payload) = decode_live_surface_frame(&ro_frame).expect("decode ro frame");
    assert_eq!(hdr.frame_seq, 1);
    assert_eq!(payload, &[0xff, 0xd8, 0x42, 0xff, 0xd9]);

    ro_ws
        .send(Message::Text(
            json!({ "type": "control.claim", "requestId": "ro-1", "expectedEpoch": 1 })
                .to_string()
                .into(),
        ))
        .await
        .expect("send ro claim");
    let ro_claim_err = recv_text_json(&mut ro_ws).await;
    assert_eq!(
        ro_claim_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    ro_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "inputId": "ro-inp-1",
                "controlEpoch": 1,
                "action": { "kind": "tap", "point": { "x": 0.25, "y": 0.75 } }
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send ro input");
    let ro_inp_err = recv_text_json(&mut ro_ws).await;
    assert_eq!(
        ro_inp_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    ro_ws
        .send(Message::Text(json!({ "type": "close" }).to_string().into()))
        .await
        .expect("close ro");
    assert_ws_closed(&mut ro_ws).await;

    let (std_token, std_session_id) = h.issue_mobile_token(
        "Standard Controller",
        "mobile:standard",
        tailnet_host,
        vec![h.allowed_project_id.clone()],
    );
    let std_auth = format!("Bearer {std_token}");

    let (status_list_a, list_a) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(status_list_a, StatusCode::OK);
    let ids_a: Vec<&str> = list_a["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .filter_map(|s| s["surfaceId"].as_str())
        .collect();
    assert!(ids_a.contains(&s1_id.as_str()));
    assert!(ids_a.contains(&s2_id.as_str()));
    assert!(!ids_a.contains(&foreign_id.as_str()));

    let missing_sid = "sess-missing-oracle";
    let (fs_get_status, fs_get_body) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    let (ms_get_status, ms_get_body) = http_json(
        ts_port,
        Method::GET,
        &format!("/api/sessions/{missing_sid}/live-surfaces"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(fs_get_status, StatusCode::NOT_FOUND);
    assert_eq!(ms_get_status, StatusCode::NOT_FOUND);
    assert_eq!(
        fs_get_body["error"]["code"].as_str(),
        Some("session_not_found")
    );
    assert_eq!(
        ms_get_body["error"]["code"].as_str(),
        Some("session_not_found")
    );
    assert_eq!(
        fs_get_body["error"]["message"].as_str(),
        Some(format!("No such session {}", h.foreign_session_id).as_str())
    );
    assert_eq!(
        ms_get_body["error"]["message"].as_str(),
        Some(format!("No such session {missing_sid}").as_str())
    );

    let missing_surface_id = "surf-missing-zero-oracle";
    for (method, foreign_path, missing_path, body) in [
        (
            Method::GET,
            format!("/api/live-surfaces/{foreign_id}"),
            format!("/api/live-surfaces/{missing_surface_id}"),
            None,
        ),
        (
            Method::DELETE,
            format!("/api/live-surfaces/{foreign_id}"),
            format!("/api/live-surfaces/{missing_surface_id}"),
            None,
        ),
        (
            Method::POST,
            format!("/api/live-surfaces/{foreign_id}/ticket"),
            format!("/api/live-surfaces/{missing_surface_id}/ticket"),
            Some(json!({})),
        ),
    ] {
        let (fs_status, fs_body) = http_json(
            ts_port,
            method.clone(),
            &foreign_path,
            Some(&std_auth),
            Some(tailnet_host),
            None,
            body.clone(),
        )
        .await;
        let (ms_status, ms_body) = http_json(
            ts_port,
            method,
            &missing_path,
            Some(&std_auth),
            Some(tailnet_host),
            None,
            body,
        )
        .await;
        assert_eq!(fs_status, StatusCode::NOT_FOUND, "path={foreign_path}");
        assert_eq!(ms_status, StatusCode::NOT_FOUND, "path={missing_path}");
        assert_eq!(fs_body, ms_body, "existence oracle on {foreign_path}");
    }

    let (fs_post_status, fs_post_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    let (ms_post_status, ms_post_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{missing_sid}/live-surfaces"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(fs_post_status, StatusCode::NOT_FOUND);
    assert_eq!(ms_post_status, StatusCode::NOT_FOUND);
    assert_eq!(
        fs_post_body["error"]["code"].as_str(),
        ms_post_body["error"]["code"].as_str()
    );
    assert!(
        fs_post_body["error"]["message"]
            .as_str()
            .expect("msg")
            .starts_with("No such session ")
    );
    assert!(
        ms_post_body["error"]["message"]
            .as_str()
            .expect("msg")
            .starts_with("No such session ")
    );

    let (_, owner_t1_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{s1_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let (_, owner_t2_val) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let mut owner_ws1 = ws_connect(
        h.server.port(),
        &format!(
            "/ws/live-surface?surfaceId={s1_id}&ticket={}",
            owner_t1_val["ticket"].as_str().expect("ot1")
        ),
        None,
        None,
        None,
    )
    .await
    .expect("owner ws1");
    let _ = recv_text_json(&mut owner_ws1).await;
    let mut owner_ws2 = ws_connect(
        h.server.port(),
        &format!(
            "/ws/live-surface?surfaceId={s2_id}&ticket={}",
            owner_t2_val["ticket"].as_str().expect("ot2")
        ),
        None,
        None,
        None,
    )
    .await
    .expect("owner ws2");
    let _ = recv_text_json(&mut owner_ws2).await;

    let (_, std_t1_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s1_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let mut std_ws1 = ws_connect(
        ts_port,
        &format!(
            "/ws/live-surface?surfaceId={s1_id}&ticket={}",
            std_t1_val["ticket"].as_str().expect("std t1")
        ),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("std ws1");
    let ready1 = recv_text_json(&mut std_ws1).await;
    assert_eq!(ready1["canControl"].as_bool(), Some(true));
    let epoch1 = ready1["controlEpoch"].as_u64().expect("epoch1");

    std_ws1
        .send(Message::Text(
            json!({ "type": "control.claim", "requestId": "std-c1", "expectedEpoch": epoch1 })
                .to_string()
                .into(),
        ))
        .await
        .expect("std claim s1");
    let claimed1 = recv_control_changed_owner(&mut std_ws1, "user").await;
    let epoch2 = claimed1["controlEpoch"].as_u64().expect("epoch2");
    let _ = recv_control_changed_owner(&mut owner_ws1, "user").await;

    std_ws1
        .send(Message::Text(
            json!({
                "type": "input",
                "inputId": "std-inp-1",
                "controlEpoch": epoch2,
                "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("std tap s1");
    let ack1 = recv_text_json(&mut std_ws1).await;
    assert_eq!(ack1["type"].as_str(), Some("input.ack"));
    assert_eq!(ack1["accepted"].as_bool(), Some(true));
    assert_eq!(recorded.lock().expect("lock").len(), 1);

    let (_, std_t2_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let mut std_ws2 = ws_connect(
        ts_port,
        &format!(
            "/ws/live-surface?surfaceId={s2_id}&ticket={}",
            std_t2_val["ticket"].as_str().expect("std t2")
        ),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("std ws2 opens surface 2");
    let ready2 = recv_text_json(&mut std_ws2).await;
    assert_eq!(ready2["type"].as_str(), Some("ready"));

    let mut saw_evict_err = false;
    for _ in 0..4 {
        let ev = recv_text_json(&mut std_ws1).await;
        if ev["type"].as_str() == Some("error")
            && ev["code"].as_str() == Some(LIVE_SURFACE_ERROR_VIEWER_LIMIT)
        {
            saw_evict_err = true;
            break;
        }
    }
    assert!(
        saw_evict_err,
        "surface 1 mobile ws must receive eviction error"
    );
    assert_ws_closed(&mut std_ws1).await;

    let released_on_switch = recv_control_changed_owner(&mut owner_ws1, "none").await;
    assert_eq!(
        released_on_switch["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_VIEWER_LIMIT)
    );

    owner_ws1
        .send(Message::Ping(vec![1, 2, 3].into()))
        .await
        .expect("owner ws1 still alive");
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), owner_ws1.next())
            .await
            .expect("pong1 timeout"),
        Some(Ok(Message::Pong(bytes))) if bytes.as_ref() == [1, 2, 3]
    ));
    owner_ws2
        .send(Message::Ping(vec![4, 5, 6].into()))
        .await
        .expect("owner ws2 still alive");
    assert!(matches!(
        tokio::time::timeout(Duration::from_secs(2), owner_ws2.next())
            .await
            .expect("pong2 timeout"),
        Some(Ok(Message::Pong(bytes))) if bytes.as_ref() == [4, 5, 6]
    ));

    let s2_epoch = ready2["controlEpoch"].as_u64().expect("s2 epoch");
    std_ws2
        .send(Message::Text(
            json!({ "type": "control.claim", "requestId": "std-c2", "expectedEpoch": s2_epoch })
                .to_string()
                .into(),
        ))
        .await
        .expect("std claim s2");
    let _ = recv_control_changed_owner(&mut std_ws2, "user").await;
    let _ = recv_control_changed_owner(&mut owner_ws2, "user").await;

    let (_, stale_ticket_after_shrink_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let stale_ticket_after_shrink = stale_ticket_after_shrink_val["ticket"]
        .as_str()
        .expect("unused ticket before shrink")
        .to_string();

    assert!(
        h.server
            .state()
            .batch2_state
            .set_mobile_session_allowed_projects(
                &std_session_id,
                vec![h.foreign_project_id.clone()]
            )
    );
    let shrink_err = recv_error_code(&mut std_ws2, LIVE_SURFACE_ERROR_FORBIDDEN).await;
    assert_eq!(
        shrink_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    assert_ws_closed(&mut std_ws2).await;
    let released_on_shrink = recv_control_changed_owner(&mut owner_ws2, "none").await;
    assert_eq!(
        released_on_shrink["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );

    assert!(
        h.server
            .state()
            .batch2_state
            .set_mobile_session_allowed_projects(
                &std_session_id,
                vec![h.allowed_project_id.clone()]
            )
    );
    let (purged_status, _) = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={s2_id}&ticket={stale_ticket_after_shrink}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect_err("ticket issued before scope shrink must stay purged even after re-grant");
    assert_eq!(purged_status, StatusCode::UNAUTHORIZED);

    let (empty_scope_token, empty_scope_sid) = h.issue_mobile_token(
        "Narrowed To Empty",
        "mobile:standard",
        tailnet_host,
        vec![h.allowed_project_id.clone()],
    );
    let empty_scope_auth = format!("Bearer {empty_scope_token}");
    let (_, empty_ws_t_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&empty_scope_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let (_, empty_unused_t_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&empty_scope_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let empty_unused_ticket = empty_unused_t_val["ticket"]
        .as_str()
        .expect("empty unused ticket")
        .to_string();
    let mut empty_ws = ws_connect(
        ts_port,
        &format!(
            "/ws/live-surface?surfaceId={s2_id}&ticket={}",
            empty_ws_t_val["ticket"].as_str().expect("empty ws ticket")
        ),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("empty scope ws connects while allowed");
    let empty_ready = recv_text_json(&mut empty_ws).await;
    let empty_epoch = empty_ready["controlEpoch"].as_u64().expect("empty epoch");
    empty_ws
        .send(Message::Text(
            json!({ "type": "control.claim", "requestId": "empty-c1", "expectedEpoch": empty_epoch })
                .to_string()
                .into(),
        ))
        .await
        .expect("empty scope claims control");
    let _ = recv_control_changed_owner(&mut empty_ws, "user").await;
    let _ = recv_control_changed_owner(&mut owner_ws2, "user").await;

    assert!(
        h.server
            .state()
            .batch2_state
            .set_mobile_session_allowed_projects(&empty_scope_sid, Vec::new())
    );
    let empty_shrink_err = recv_error_code(&mut empty_ws, LIVE_SURFACE_ERROR_FORBIDDEN).await;
    assert_eq!(
        empty_shrink_err["code"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    assert_ws_closed(&mut empty_ws).await;
    let released_on_empty_shrink = recv_control_changed_owner(&mut owner_ws2, "none").await;
    assert_eq!(
        released_on_empty_shrink["reasonCode"].as_str(),
        Some(LIVE_SURFACE_ERROR_FORBIDDEN)
    );
    let (empty_ticket_status, _) = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={s2_id}&ticket={empty_unused_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect_err("unused ticket must be purged when restricted scope shrinks to empty");
    assert_eq!(empty_ticket_status, StatusCode::UNAUTHORIZED);
    for (method, path, body) in [
        (
            Method::GET,
            format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
            None,
        ),
        (Method::GET, format!("/api/live-surfaces/{s2_id}"), None),
        (
            Method::POST,
            format!("/api/live-surfaces/{s2_id}/ticket"),
            Some(json!({})),
        ),
    ] {
        let (st, _) = http_json(
            ts_port,
            method,
            &path,
            Some(&empty_scope_auth),
            Some(tailnet_host),
            None,
            body,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "empty narrowed scope must deny {path}"
        );
    }

    let (_, revoke_ws_ticket_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let (_, unused_before_revoke_val) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{s2_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let unused_before_revoke = unused_before_revoke_val["ticket"]
        .as_str()
        .expect("unused before revoke")
        .to_string();

    let mut std_ws3 = ws_connect(
        ts_port,
        &format!(
            "/ws/live-surface?surfaceId={s2_id}&ticket={}",
            revoke_ws_ticket_val["ticket"].as_str().expect("rt")
        ),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("std ws3");
    let ready3 = recv_text_json(&mut std_ws3).await;
    let s2_epoch3 = ready3["controlEpoch"].as_u64().expect("s2 epoch3");
    std_ws3
        .send(Message::Text(
            json!({ "type": "control.claim", "requestId": "std-c3", "expectedEpoch": s2_epoch3 })
                .to_string()
                .into(),
        ))
        .await
        .expect("std claim s2 before revoke");
    let _ = recv_control_changed_owner(&mut std_ws3, "user").await;
    let _ = recv_control_changed_owner(&mut owner_ws2, "user").await;

    let (del_status, del_body) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/mobile/devices/{std_session_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK, "del_body={del_body}");

    let revoke_err = recv_error_code(&mut std_ws3, "unauthorized").await;
    assert_eq!(revoke_err["code"].as_str(), Some("unauthorized"));
    assert_ws_closed(&mut std_ws3).await;

    let released_on_revoke = recv_control_changed_owner(&mut owner_ws2, "none").await;
    assert_eq!(
        released_on_revoke["reasonCode"].as_str(),
        Some("session_revoked")
    );

    let (after_revoke_status, _) = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={s2_id}&ticket={unused_before_revoke}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect_err("unused ticket must be purged on DELETE /api/mobile/devices/:id");
    assert_eq!(after_revoke_status, StatusCode::UNAUTHORIZED);

    let mgr = Arc::new(LiveSurfaceSessionManager::new());
    let live_s = mgr
        .create_surface(
            "sess-x",
            serde_json::from_value(json!({ "kind": "android", "viewerMode": "mobile_single" }))
                .expect("req"),
            true,
        )
        .expect("live_s");
    let closed_s = mgr
        .create_surface(
            "sess-x",
            serde_json::from_value(json!({ "kind": "ios", "viewerMode": "pip" })).expect("req"),
            true,
        )
        .expect("closed_s");
    let live_slot = mgr.get_slot(&live_s.surface_id).expect("live slot");
    let closed_slot = mgr.get_slot(&closed_s.surface_id).expect("closed slot");
    let _viewer = mgr
        .register_viewer(
            &live_slot,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::MobileSingle,
            Some(15),
            Some("mob-closed-check".to_owned()),
        )
        .expect("register on live");
    mgr.delete_surface_async(&closed_s.surface_id)
        .await
        .expect("delete closed_s");
    assert!(
        mgr.register_viewer(
            &closed_slot,
            "mobile:standard",
            true,
            LiveSurfaceViewerMode::MobileSingle,
            Some(15),
            Some("mob-closed-check".to_owned()),
        )
        .is_err()
    );
    assert_eq!(live_slot.current_state(), LiveSurfaceState::Live);

    let _ = ts_stop.send(true);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_s3_device_in_use_conflict_anti_oracle_and_release_e2e() {
    let h = TestHarness::start("d21-s3-in-use").await;
    let _stubs = h.install_stub_live_tools("d21-s3-in-use").await;
    let owner_auth = format!("Bearer {TOKEN}");

    let (status, android_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5554",
            "viewerMode": "docked",
            "maxFps": 15
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{android_a}");
    let surf_a_id = android_a["surfaceId"].as_str().expect("surf a").to_string();

    let (conflict_status, conflict_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "EMULATOR-5554",
            "viewerMode": "docked",
            "maxFps": 15
        })),
    )
    .await;
    assert_eq!(conflict_status, StatusCode::CONFLICT, "{conflict_body}");
    assert_eq!(conflict_body["error"]["code"].as_str(), Some("in_use"));
    let conflict_msg = conflict_body["error"]["message"].as_str().unwrap_or("");
    assert!(conflict_msg.contains("사용 중"), "{conflict_msg}");
    assert!(!conflict_msg.contains(&h.allowed_session_id));
    assert!(!conflict_msg.contains(&surf_a_id));
    assert!(!conflict_msg.contains(&h.allowed_project_id));

    let (still_ok, got_a) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(still_ok, StatusCode::OK, "{got_a}");
    assert_eq!(got_a["state"].as_str(), Some("starting"));

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);

    let (reacquire_status, android_b) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5554",
            "viewerMode": "docked",
            "maxFps": 15
        })),
    )
    .await;
    assert_eq!(reacquire_status, StatusCode::CREATED, "{android_b}");

    h.shutdown().await;
}

#[tokio::test]
async fn d21_s3_archive_delete_project_archive_start_fresh_and_ws_reopen_guard_e2e() {
    let h = TestHarness::start("d21-s3-cleanup").await;
    let _stubs = h.install_stub_live_tools("d21-s3-cleanup").await;
    let owner_auth = format!("Bearer {TOKEN}");

    let (status_a, surf_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-a",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(status_a, StatusCode::CREATED, "{surf_a}");
    let surf_a_id = surf_a["surfaceId"].as_str().expect("surf a id").to_string();

    let (status_b, surf_b) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-b",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(status_b, StatusCode::CREATED, "{surf_b}");
    let surf_b_id = surf_b["surfaceId"].as_str().expect("surf b id").to_string();

    let (t_status, ticket_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surf_a_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(t_status, StatusCode::OK, "{ticket_a}");
    let ticket_a_str = ticket_a["ticket"].as_str().expect("ticket a");

    let (t2_status, spare_ticket_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surf_a_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(t2_status, StatusCode::OK, "{spare_ticket_a}");
    let spare_ticket_str = spare_ticket_a["ticket"].as_str().expect("spare ticket");

    let mut ws_a = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surf_a_id}&ticket={ticket_a_str}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws a connected");
    let ready = recv_text_json(&mut ws_a).await;
    assert_eq!(ready["type"].as_str(), Some("ready"));

    let (arch_status, arch_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/archive", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(arch_status, StatusCode::OK, "{arch_body}");

    let ended = recv_text_json(&mut ws_a).await;
    assert_eq!(ended["type"].as_str(), Some("ended"));
    assert_eq!(ended["reasonCode"].as_str(), Some("session_archived"));
    assert_ws_closed(&mut ws_a).await;

    let (get_a_status, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_a_status, StatusCode::NOT_FOUND);

    let (spare_status, _) = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surf_a_id}&ticket={spare_ticket_str}"),
        None,
        None,
        None,
    )
    .await
    .expect_err("spare ticket rejected after archive");
    assert_eq!(spare_status, StatusCode::UNAUTHORIZED);

    let (create_arch_status, create_arch_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(
        create_arch_status,
        StatusCode::CONFLICT,
        "{create_arch_body}"
    );
    assert_eq!(
        create_arch_body["error"]["code"].as_str(),
        Some("session_archived")
    );

    let (get_b_status, got_b) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_b_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_b_status, StatusCode::OK, "{got_b}");
    assert_eq!(got_b["state"].as_str(), Some("starting"));

    let (reacq_status, reacq_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-a",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(reacq_status, StatusCode::CREATED, "{reacq_body}");

    let (del_sess_status, del_sess_body) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/sessions/{}", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_sess_status, StatusCode::OK, "{del_sess_body}");

    let (get_b_after_del, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_b_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_b_after_del, StatusCode::NOT_FOUND);

    let proj_c_path = h.data_dir.join("proj-c-d21");
    std::fs::create_dir_all(&proj_c_path).expect("proj c dir");
    let (pc_status, pc_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/projects",
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "name": "Proj C D21",
            "path": proj_c_path.to_string_lossy()
        })),
    )
    .await;
    assert!(pc_status.is_success(), "{pc_status} {pc_body}");
    let proj_c_id = pc_body["project"]["id"]
        .as_str()
        .or_else(|| pc_body["id"].as_str())
        .expect("proj c id")
        .to_string();

    let (sc_status, sc_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/sessions",
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "projectId": proj_c_id,
            "title": "Proj C Session",
            "provider": "claude"
        })),
    )
    .await;
    assert!(sc_status.is_success(), "{sc_status} {sc_body}");
    let sess_c_id = sc_body["session"]["id"]
        .as_str()
        .or_else(|| sc_body["id"].as_str())
        .expect("sess c id")
        .to_string();

    let (sc_surf_status, sc_surf) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_c_id}/live-surfaces"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-b",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(sc_surf_status, StatusCode::CREATED, "{sc_surf}");
    let surf_c_id = sc_surf["surfaceId"]
        .as_str()
        .expect("surf c id")
        .to_string();

    let mut browser_ws = ws_connect(
        h.server.port(),
        &format!("/ws/browser?sessionId={sess_c_id}"),
        None,
        Some(&owner_auth),
        None,
    )
    .await
    .expect("browser ws connected");
    let _init_state = recv_text_json(&mut browser_ws).await;

    let (arch_proj_status, arch_proj_body) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/projects/{proj_c_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(arch_proj_status, StatusCode::OK, "{arch_proj_body}");

    let (get_c_after_proj, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_c_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_c_after_proj, StatusCode::NOT_FOUND);

    let (create_c_after_proj, create_c_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_c_id}/live-surfaces"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(create_c_after_proj, StatusCode::CONFLICT, "{create_c_body}");
    assert_eq!(
        create_c_body["error"]["code"].as_str(),
        Some("project_archived")
    );

    browser_ws
        .send(Message::Text(json!({ "type": "open" }).to_string().into()))
        .await
        .expect("send open on archived project browser ws");
    let mut saw_closed_tabs = false;
    let mut saw_closed_state = false;
    let reopen_err = loop {
        let ev = recv_text_json(&mut browser_ws).await;
        match ev["type"].as_str() {
            Some("tabs") => {
                assert_eq!(ev["tabs"].as_array().map(Vec::len), Some(0), "{ev}");
                saw_closed_tabs = true;
            }
            Some("state") => {
                assert_eq!(ev["open"].as_bool(), Some(false), "{ev}");
                saw_closed_state = true;
            }
            _ => break ev,
        }
    };
    assert!(saw_closed_tabs, "expected tabs close broadcast");
    assert!(saw_closed_state, "expected state close broadcast");
    assert_eq!(reopen_err["type"].as_str(), Some("error"), "{reopen_err}");
    assert_eq!(reopen_err["code"].as_str(), Some("project_archived"));
    let _ = browser_ws.close(None).await;

    let (pm_status, pm_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/orchestration/orchestrator",
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "provider": "claude" })),
    )
    .await;
    assert!(pm_status.is_success(), "{pm_status} {pm_body}");
    let orch_id = pm_body["session"]["id"]
        .as_str()
        .or_else(|| pm_body["id"].as_str())
        .expect("orch id")
        .to_string();

    let (orch_surf_status, orch_surf) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{orch_id}/live-surfaces"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-b",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(orch_surf_status, StatusCode::CREATED, "{orch_surf}");
    let orch_surf_id = orch_surf["surfaceId"]
        .as_str()
        .expect("orch surf")
        .to_string();

    let (fresh_status, fresh_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/orchestration/orchestrator/start-fresh",
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "provider": "claude" })),
    )
    .await;
    assert!(fresh_status.is_success(), "{fresh_status} {fresh_body}");
    let new_orch_id = fresh_body["session"]["id"]
        .as_str()
        .or_else(|| fresh_body["id"].as_str())
        .expect("new orch id")
        .to_string();
    assert_ne!(new_orch_id, orch_id);

    let (old_orch_surf_status, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{orch_surf_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(old_orch_surf_status, StatusCode::NOT_FOUND);

    let (new_orch_reacq_status, new_orch_reacq) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{new_orch_id}/live-surfaces"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-arch-b",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(
        new_orch_reacq_status,
        StatusCode::CREATED,
        "{new_orch_reacq}"
    );

    h.shutdown().await;
}

#[tokio::test]
async fn d21_s3_rest_browser_open_rejects_archived_session_and_project_e2e() {
    let h = TestHarness::start("d21-s3-br-open").await;
    let owner_auth = format!("Bearer {TOKEN}");

    let (arch_status, arch_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/archive", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(arch_status, StatusCode::OK, "{arch_body}");

    let (open_sess_status, open_sess_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/browser/open", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(open_sess_status, StatusCode::CONFLICT, "{open_sess_body}");
    assert_eq!(
        open_sess_body["error"]["code"].as_str(),
        Some("session_archived")
    );

    let (proj_arch_status, proj_arch_body) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/projects/{}", h.foreign_project_id),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(proj_arch_status, StatusCode::OK, "{proj_arch_body}");

    let (open_proj_status, open_proj_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/browser/open", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(open_proj_status, StatusCode::CONFLICT, "{open_proj_body}");
    assert_eq!(
        open_proj_body["error"]["code"].as_str(),
        Some("project_archived")
    );

    h.shutdown().await;
}

#[tokio::test]
async fn d21_s3_af_project_remove_cleans_live_surface_releases_device_and_closes_browser_e2e() {
    let h = TestHarness::start("d21-s3-af-rem").await;
    let _stubs = h.install_stub_live_tools("d21-s3-af-rem").await;
    let owner_auth = format!("Bearer {TOKEN}");

    let repo_dir = h.data_dir.join("repo-af-rem");
    let state_root = h.data_dir.join("af-state-root");
    let fake_af = h.data_dir.join("fake-af");
    std::fs::create_dir_all(&repo_dir).expect("repo dir");
    std::fs::create_dir_all(&state_root).expect("state root");
    let sha = "a".repeat(64);
    let script = format!(
        "#!/bin/sh\n         if [ \"$1\" = \"state-root\" ]; then\n           echo '{{\"resolved\":\"{}\"}}'\n           exit 0\n         fi\n         case \"$1\" in --version|capabilities) exit 0 ;; esac\n         if [ \"$1\" = \"project\" ] && [ \"$2\" = \"add\" ]; then\n           printf '{{\"added\":true,\"kit\":{{\"action\":\"installed\",\"capabilities\":[\"afdesk/5\"],\"differs_from_machine\":false,\"digest\":\"{sha}\",\"version\":\"2.0.0\"}},\"project\":{{\"id\":\"proj-af-rem\",\"path\":\"%s\"}}}}\\n' \"$3\"\n           exit 0\n         fi\n         echo '{{\"ok\":true}}'\n",
        state_root.display(),
    );
    std::fs::write(&fake_af, script).expect("write fake af");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&fake_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake af");
    }
    std::fs::write(
        h.data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": fake_af.display().to_string() } }).to_string(),
    )
    .expect("write tools.lock.json");

    let (add_status, add_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/af/project-add",
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "path": repo_dir.to_string_lossy() })),
    )
    .await;
    assert_eq!(add_status, StatusCode::OK, "{add_body}");

    let (sess_status, sess_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/sessions",
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "projectId": "proj-af-rem",
            "title": "Af Remove Session",
            "provider": "claude"
        })),
    )
    .await;
    assert!(sess_status.is_success(), "{sess_status} {sess_body}");
    let sess_id = sess_body["session"]["id"]
        .as_str()
        .or_else(|| sess_body["id"].as_str())
        .expect("sess id")
        .to_string();

    let (surf_status, surf_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_id}/live-surfaces"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-af-remove",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(surf_status, StatusCode::CREATED, "{surf_body}");
    let surf_id = surf_body["surfaceId"]
        .as_str()
        .expect("surf id")
        .to_string();

    let mut browser_ws = ws_connect(
        h.server.port(),
        &format!("/ws/browser?sessionId={sess_id}"),
        None,
        Some(&owner_auth),
        None,
    )
    .await
    .expect("browser ws connected");
    let _init_state = recv_text_json(&mut browser_ws).await;

    let fake_browser = install_fake_workbench_browser(&h).await;
    let closes_before_rem = fake_browser.close_count();
    let pids_before_rem = fake_browser.pid_count();
    let (wb_open_status, wb_open_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_id}/browser/open"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(wb_open_status, StatusCode::OK, "{wb_open_body}");
    assert_eq!(wb_open_body["tabs"].as_array().map(Vec::len), Some(1));
    let rem_browser_pid = fake_browser.wait_for_new_pid(pids_before_rem).await;

    let (wb_tabs_before, wb_tabs_before_body) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/sessions/{sess_id}/browser/tabs"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(wb_tabs_before, StatusCode::OK, "{wb_tabs_before_body}");
    assert_eq!(wb_tabs_before_body["open"].as_bool(), Some(true));

    let (rem_status, rem_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/af/project-remove",
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "id": "proj-af-rem" })),
    )
    .await;
    assert_eq!(rem_status, StatusCode::OK, "{rem_body}");

    let (get_after_rem, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_after_rem, StatusCode::NOT_FOUND);

    let (wb_tabs_after, wb_tabs_after_body) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/sessions/{sess_id}/browser/tabs"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(wb_tabs_after, StatusCode::OK, "{wb_tabs_after_body}");
    assert_eq!(wb_tabs_after_body["open"].as_bool(), Some(false));
    assert_eq!(wb_tabs_after_body["tabs"].as_array().map(Vec::len), Some(0));
    assert!(
        fake_browser.close_count() > closes_before_rem,
        "expected fake CDP connection to close on project remove"
    );
    assert_pid_exited(rem_browser_pid).await;

    let (reacq_status, reacq_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd-af-remove",
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(reacq_status, StatusCode::CREATED, "{reacq_body}");

    browser_ws
        .send(Message::Text(json!({ "type": "open" }).to_string().into()))
        .await
        .expect("send open on removed project browser ws");
    let mut saw_closed_tabs = false;
    let mut saw_closed_state = false;
    let reopen_err = loop {
        let ev = recv_text_json(&mut browser_ws).await;
        match ev["type"].as_str() {
            Some("tabs") => {
                if ev["tabs"].as_array().map(Vec::len) == Some(0) {
                    saw_closed_tabs = true;
                }
            }
            Some("state") => {
                if ev["open"].as_bool() == Some(false) {
                    saw_closed_state = true;
                }
            }
            Some("error") => break ev,
            _ => {}
        }
    };
    assert!(saw_closed_tabs, "expected tabs close broadcast");
    assert!(saw_closed_state, "expected state close broadcast");
    assert_eq!(reopen_err["type"].as_str(), Some("error"), "{reopen_err}");
    assert_eq!(reopen_err["code"].as_str(), Some("project_archived"));
    let _ = browser_ws.close(None).await;

    let (open_after_rem, open_after_rem_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_id}/browser/open"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(
        open_after_rem,
        StatusCode::CONFLICT,
        "{open_after_rem_body}"
    );
    assert_eq!(
        open_after_rem_body["error"]["code"].as_str(),
        Some("project_archived")
    );

    fake_browser.abort();
    h.shutdown().await;
}

type CloseGate = (Arc<tokio::sync::Notify>, Arc<tokio::sync::Notify>);

struct FakeWorkbenchBrowser {
    handle: tokio::task::JoinHandle<()>,
    cdp_closes: Arc<AtomicU64>,
    pid_file: PathBuf,
    close_gate: Arc<Mutex<Option<CloseGate>>>,
}

impl FakeWorkbenchBrowser {
    fn close_count(&self) -> u64 {
        self.cdp_closes.load(Ordering::SeqCst)
    }

    fn pid_count(&self) -> usize {
        fs::read_to_string(&self.pid_file)
            .map(|raw| raw.lines().filter(|l| !l.trim().is_empty()).count())
            .unwrap_or(0)
    }

    async fn wait_for_new_pid(&self, before_count: usize) -> u32 {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
        loop {
            if let Ok(raw) = fs::read_to_string(&self.pid_file) {
                let pids: Vec<&str> = raw.lines().filter(|l| !l.trim().is_empty()).collect();
                if pids.len() > before_count {
                    return pids[pids.len() - 1]
                        .trim()
                        .parse::<u32>()
                        .expect("parse fake chrome pid");
                }
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for fake chrome pid"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    fn arm_close_gate(&self) -> CloseGate {
        let gate = (
            Arc::new(tokio::sync::Notify::new()),
            Arc::new(tokio::sync::Notify::new()),
        );
        *self.close_gate.lock().unwrap_or_else(|e| e.into_inner()) =
            Some((Arc::clone(&gate.0), Arc::clone(&gate.1)));
        gate
    }

    fn abort(self) {
        self.handle.abort();
    }
}

async fn assert_pid_exited(pid: u32) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let status = tokio::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .await
            .expect("run kill -0");
        if !status.success() {
            return;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "fake browser process {pid} is still alive after cleanup"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

struct GatedProjectCleanup {
    inner: Arc<dyn af_desk_server::features::af_cli::context::ProjectArchiveCleanup>,
    entered: Arc<tokio::sync::Notify>,
    release: Arc<tokio::sync::Notify>,
}

impl af_desk_server::features::af_cli::context::ProjectArchiveCleanup for GatedProjectCleanup {
    fn cleanup_archived_project<'a>(
        &'a self,
        db: Arc<af_desk_db::DeskDb>,
        project_id: String,
        pre_sids: Vec<String>,
    ) -> af_desk_server::features::af_cli::context::ProjectArchiveCleanupFuture<'a> {
        let inner = Arc::clone(&self.inner);
        let entered = Arc::clone(&self.entered);
        let release = Arc::clone(&self.release);
        Box::pin(async move {
            entered.notify_one();
            release.notified().await;
            inner
                .cleanup_archived_project(db, project_id, pre_sids)
                .await;
        })
    }
}

async fn install_fake_workbench_browser(h: &TestHarness) -> FakeWorkbenchBrowser {
    use std::os::unix::fs::PermissionsExt;

    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind fake cdp");
    let port = listener.local_addr().expect("fake cdp addr").port();
    let pid_file = h.data_dir.join("wb-pids.txt");
    let binary = h.data_dir.join("fake-workbench-chrome");
    fs::write(
        &binary,
        format!(
            "#!/bin/sh\nfor arg in \"$@\"; do\n  case \"$arg\" in --user-data-dir=*) profile=\"${{arg#*=}}\" ;; esac\ndone\nprintf '%s\\n' \"$$\" >> '{}'\nprintf '%s\\n' '{port}' \"/devtools/browser/$$\" > \"$profile/DevToolsActivePort\"\nexec /bin/sleep 120\n",
            pid_file.display()
        ),
    )
    .expect("write fake workbench chrome");
    fs::set_permissions(&binary, fs::Permissions::from_mode(0o755))
        .expect("chmod fake workbench chrome");
    h.server.set_test_live_browser_bin(Some(binary)).await;
    let cdp_closes = Arc::new(AtomicU64::new(0));
    let closes_bg = Arc::clone(&cdp_closes);
    let close_gate: Arc<Mutex<Option<CloseGate>>> = Arc::new(Mutex::new(None));
    let gate_bg = Arc::clone(&close_gate);

    let handle = tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let closes_conn = Arc::clone(&closes_bg);
            let gate_conn = Arc::clone(&gate_bg);
            tokio::spawn(async move {
                let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
                    return;
                };
                while let Some(Ok(Message::Text(text))) = ws.next().await {
                    let Ok(req) = serde_json::from_str::<Value>(&text) else {
                        continue;
                    };
                    let Some(id) = req.get("id").and_then(Value::as_u64) else {
                        continue;
                    };
                    let method = req.get("method").and_then(Value::as_str).unwrap_or("");
                    if method == "Browser.close" {
                        let active_gate =
                            gate_conn.lock().unwrap_or_else(|e| e.into_inner()).take();
                        if let Some((entered, release)) = active_gate {
                            entered.notify_one();
                            release.notified().await;
                        }
                    }
                    let result = match method {
                        "Target.getTargets" => json!({
                            "targetInfos": [{
                                "targetId": "page-1",
                                "type": "page",
                                "url": "about:blank",
                                "title": "Fixture"
                            }]
                        }),
                        "Target.attachToTarget" => json!({ "sessionId": "cdp-s1" }),
                        _ => json!({}),
                    };
                    if ws
                        .send(Message::Text(
                            json!({ "id": id, "result": result }).to_string().into(),
                        ))
                        .await
                        .is_err()
                    {
                        break;
                    }
                    if method == "Browser.close" {
                        break;
                    }
                }
                closes_conn.fetch_add(1, Ordering::SeqCst);
            });
        }
    });
    FakeWorkbenchBrowser {
        handle,
        cdp_closes,
        pid_file,
        close_gate,
    }
}

struct CleanupExpectation<'a> {
    session_id: &'a str,
    surface_id: &'a str,
    target_id: &'a str,
    browser_pid: u32,
    closes_before: u64,
    expect_session_deleted: bool,
}

async fn assert_surface_device_and_browser_cleaned(
    h: &TestHarness,
    owner_auth: &str,
    fake_browser: &FakeWorkbenchBrowser,
    expected: CleanupExpectation<'_>,
) {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (surf_status, _) = http_json(
            h.server.port(),
            Method::GET,
            &format!("/api/live-surfaces/{}", expected.surface_id),
            Some(owner_auth),
            None,
            None,
            None,
        )
        .await;
        let (tabs_status, tabs_body) = http_json(
            h.server.port(),
            Method::GET,
            &format!("/api/sessions/{}/browser/tabs", expected.session_id),
            Some(owner_auth),
            None,
            None,
            None,
        )
        .await;
        let browser_closed = fake_browser.close_count() > expected.closes_before
            && if expected.expect_session_deleted {
                tabs_status == StatusCode::NOT_FOUND
            } else {
                tabs_status == StatusCode::OK
                    && tabs_body["open"].as_bool() == Some(false)
                    && tabs_body["tabs"].as_array().map(Vec::len) == Some(0)
            };
        if surf_status == StatusCode::NOT_FOUND && browser_closed {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "cleanup timed out for {}: surf_status={surf_status} tabs_status={tabs_status} tabs_body={tabs_body} cdp_closes={} before={}",
            expected.session_id,
            fake_browser.close_count(),
            expected.closes_before
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    assert_pid_exited(expected.browser_pid).await;

    let (reacq_status, reacq_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": expected.target_id,
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(reacq_status, StatusCode::CREATED, "{reacq_body}");
}

async fn setup_session_with_surface_and_browser(
    h: &TestHarness,
    owner_auth: &str,
    fake_browser: &FakeWorkbenchBrowser,
    project_id: &str,
    title: &str,
    target_id: &str,
) -> (String, String, u32) {
    let (sess_status, sess_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/sessions",
        Some(owner_auth),
        None,
        None,
        Some(json!({
            "projectId": project_id,
            "title": title,
            "provider": "claude"
        })),
    )
    .await;
    assert!(sess_status.is_success(), "{sess_status} {sess_body}");
    let sess_id = sess_body["session"]["id"]
        .as_str()
        .or_else(|| sess_body["id"].as_str())
        .expect("sess id")
        .to_string();

    let (surf_status, surf_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_id}/live-surfaces"),
        Some(owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": target_id,
            "viewerMode": "docked"
        })),
    )
    .await;
    assert_eq!(surf_status, StatusCode::CREATED, "{surf_body}");
    let surf_id = surf_body["surfaceId"]
        .as_str()
        .expect("surf id")
        .to_string();

    let pids_before = fake_browser.pid_count();
    let (open_status, open_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{sess_id}/browser/open"),
        Some(owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(open_status, StatusCode::OK, "{open_body}");
    let browser_pid = fake_browser.wait_for_new_pid(pids_before).await;

    let (tabs_status, tabs_body) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/sessions/{sess_id}/browser/tabs"),
        Some(owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(tabs_status, StatusCode::OK, "{tabs_body}");
    assert_eq!(tabs_body["open"].as_bool(), Some(true));
    assert_eq!(tabs_body["tabs"].as_array().map(Vec::len), Some(1));

    (sess_id, surf_id, browser_pid)
}

#[tokio::test]
async fn d21_s3_cancel_safe_project_archive_session_archive_and_delete_e2e() {
    let h = TestHarness::start("d21-s3-cancel").await;
    let adb_dir = temp_dir("d21-s3-cancel-adb");
    let fake_adb = adb_dir.join("adb");
    write_executable(&fake_adb, "#!/bin/sh\nexit 1\n");
    h.server
        .state()
        .batch3_state
        .live_surface_bridges
        .set_test_tool_path("adb", Some(fake_adb));
    let owner_auth = format!("Bearer {TOKEN}");
    let fake_browser = install_fake_workbench_browser(&h).await;
    let server_state = h.server.state();
    let db = server_state.db.clone().expect("server db");

    let proj_dir = h.data_dir.join("repo-cancel-proj");
    fs::create_dir_all(&proj_dir).expect("cancel proj dir");
    let (proj_status, proj_body) = http_json(
        h.server.port(),
        Method::POST,
        "/api/projects",
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "name": "Cancel Proj", "path": proj_dir.to_string_lossy() })),
    )
    .await;
    assert!(proj_status.is_success(), "{proj_status} {proj_body}");
    let cancel_proj_id = proj_body["project"]["id"]
        .as_str()
        .or_else(|| proj_body["id"].as_str())
        .expect("cancel proj id")
        .to_string();

    let (sess_p, surf_p, pid_p) = setup_session_with_surface_and_browser(
        &h,
        &owner_auth,
        &fake_browser,
        &cancel_proj_id,
        "Cancel Project Session",
        "avd-cancel-proj",
    )
    .await;
    let closes_before_p = fake_browser.close_count();
    let gate_entered_p = Arc::new(tokio::sync::Notify::new());
    let gate_release_p = Arc::new(tokio::sync::Notify::new());
    let cleanup_arc: Arc<dyn af_desk_server::features::af_cli::context::ProjectArchiveCleanup> =
        Arc::new(GatedProjectCleanup {
            inner: Arc::clone(&server_state.batch3_state)
                as Arc<dyn af_desk_server::features::af_cli::context::ProjectArchiveCleanup>,
            entered: Arc::clone(&gate_entered_p),
            release: Arc::clone(&gate_release_p),
        });
    let cancel_proj_fut = af_desk_server::features::af_cli::context::archive_project_and_cleanup(
        &db,
        &cancel_proj_id,
        Some(cleanup_arc),
        None,
    );
    let db_proj_watch = Arc::clone(&db);
    let proj_id_watch = cancel_proj_id.clone();
    let proj_watch = async move {
        loop {
            if db_proj_watch
                .get_project(&proj_id_watch)
                .is_ok_and(|p| p.archived_at.is_some())
            {
                break;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::select! {
        biased;
        _ = proj_watch => {}
        res = cancel_proj_fut => {
            panic!("expected project archive cancellation after DB commit, got {res:?}");
        }
    }
    assert!(
        db.get_project(&cancel_proj_id)
            .expect("archived project")
            .archived_at
            .is_some()
    );
    tokio::time::timeout(Duration::from_secs(5), gate_entered_p.notified())
        .await
        .expect("timed out waiting for detached project archive cleanup gate");
    gate_release_p.notify_one();
    assert_surface_device_and_browser_cleaned(
        &h,
        &owner_auth,
        &fake_browser,
        CleanupExpectation {
            session_id: &sess_p,
            surface_id: &surf_p,
            target_id: "avd-cancel-proj",
            browser_pid: pid_p,
            closes_before: closes_before_p,
            expect_session_deleted: false,
        },
    )
    .await;

    let (sess_a, surf_a, pid_a) = setup_session_with_surface_and_browser(
        &h,
        &owner_auth,
        &fake_browser,
        &h.allowed_project_id,
        "Cancel Archive Session",
        "avd-cancel-arch",
    )
    .await;
    let closes_before_a = fake_browser.close_count();
    let (close_entered_a, close_release_a) = fake_browser.arm_close_gate();
    let archive_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &server_state.model_discovery,
        db: &db,
        b2: &server_state.batch2_state,
        state: &server_state.batch3_state,
        realtime: &server_state.batch4_state,
        data_dir: &h.data_dir,
        host_state: &server_state.host_state,
        ingress_mode: &IngressMode::Local,
        actor: "local:owner",
        install_token: TOKEN,
        version: "0.0.0-d21-s3-cancel",
        port: h.server.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: Some(TOKEN),
        raw_query: None,
        body: &[],
    };
    let archive_path = format!("/api/sessions/{sess_a}/archive");
    let archive_fut = af_desk_server::routes_batch3::try_handle_batch3_with_headers(
        &Method::POST,
        &archive_path,
        None,
        &archive_ctx,
    );
    tokio::select! {
        biased;
        _ = close_entered_a.notified() => {}
        _ = archive_fut => {
            panic!("expected session archive cancellation while cleanup is gated");
        }
    }
    assert!(
        db.get_session(&sess_a)
            .is_ok_and(|s| s.archived_at.is_some()),
        "archive commit must have completed before cancellation"
    );
    assert!(
        server_state
            .batch3_state
            .session_lock(&sess_a)
            .try_lock()
            .is_err(),
        "detached archive task must keep session_lock until cleanup finishes"
    );
    close_release_a.notify_one();
    assert_surface_device_and_browser_cleaned(
        &h,
        &owner_auth,
        &fake_browser,
        CleanupExpectation {
            session_id: &sess_a,
            surface_id: &surf_a,
            target_id: "avd-cancel-arch",
            browser_pid: pid_a,
            closes_before: closes_before_a,
            expect_session_deleted: false,
        },
    )
    .await;
    let _ = tokio::time::timeout(
        Duration::from_secs(5),
        server_state.batch3_state.session_lock(&sess_a).lock(),
    )
    .await
    .expect("timed out waiting for archive session_lock release");

    let (sess_d, surf_d, pid_d) = setup_session_with_surface_and_browser(
        &h,
        &owner_auth,
        &fake_browser,
        &h.allowed_project_id,
        "Cancel Delete Session",
        "avd-cancel-del",
    )
    .await;
    let closes_before_d = fake_browser.close_count();
    let (close_entered_d, close_release_d) = fake_browser.arm_close_gate();
    let mut del_ws = ws_connect(
        h.server.port(),
        &format!("/ws/browser?sessionId={sess_d}"),
        None,
        Some(&owner_auth),
        None,
    )
    .await
    .expect("del browser ws");
    let del_init = recv_text_json(&mut del_ws).await;
    assert_eq!(del_init["open"].as_bool(), Some(true), "{del_init}");
    let delete_ctx = af_desk_server::routes_batch3::Batch3Context {
        model_discovery: &server_state.model_discovery,
        db: &db,
        b2: &server_state.batch2_state,
        state: &server_state.batch3_state,
        realtime: &server_state.batch4_state,
        data_dir: &h.data_dir,
        host_state: &server_state.host_state,
        ingress_mode: &IngressMode::Local,
        actor: "local:owner",
        install_token: TOKEN,
        version: "0.0.0-d21-s3-cancel",
        port: h.server.port(),
        csp_host: None,
        skip_csp: true,
        bearer_token: Some(TOKEN),
        raw_query: None,
        body: &[],
    };
    let delete_path = format!("/api/sessions/{sess_d}");
    let delete_fut = af_desk_server::routes_batch3::try_handle_batch3_with_headers(
        &Method::DELETE,
        &delete_path,
        None,
        &delete_ctx,
    );
    tokio::select! {
        biased;
        _ = close_entered_d.notified() => {}
        _ = delete_fut => {
            panic!("expected session delete cancellation while cleanup is gated");
        }
    }
    assert!(
        matches!(
            db.get_session(&sess_d),
            Err(af_desk_db::DbError::NotFound { .. })
        ),
        "delete commit must have completed before cancellation"
    );
    assert!(
        server_state
            .batch3_state
            .session_lock(&sess_d)
            .try_lock()
            .is_err(),
        "detached delete task must keep session_lock until cleanup finishes"
    );
    close_release_d.notify_one();
    assert_surface_device_and_browser_cleaned(
        &h,
        &owner_auth,
        &fake_browser,
        CleanupExpectation {
            session_id: &sess_d,
            surface_id: &surf_d,
            target_id: "avd-cancel-del",
            browser_pid: pid_d,
            closes_before: closes_before_d,
            expect_session_deleted: true,
        },
    )
    .await;
    let _ = tokio::time::timeout(
        Duration::from_secs(5),
        server_state.batch3_state.session_lock(&sess_d).lock(),
    )
    .await
    .expect("timed out waiting for delete session_lock release");
    let mut saw_del_tabs = false;
    let mut saw_del_state = false;
    while !(saw_del_tabs && saw_del_state) {
        let ev = recv_text_json(&mut del_ws).await;
        match ev["type"].as_str() {
            Some("tabs") if ev["tabs"].as_array().map(Vec::len) == Some(0) => saw_del_tabs = true,
            Some("state") if ev["open"].as_bool() == Some(false) => saw_del_state = true,
            _ => {}
        }
    }
    let _ = del_ws.close(None).await;

    fake_browser.abort();
    h.shutdown().await;
}

fn minimal_png(width: u32, height: u32) -> Vec<u8> {
    let mut out = Vec::with_capacity(33);
    out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
    out.extend_from_slice(&13u32.to_be_bytes());
    out.extend_from_slice(b"IHDR");
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&[8, 6, 0, 0, 0]);
    out.extend_from_slice(&[0, 0, 0, 0]);
    out
}

fn minimal_jpeg(width: u16, height: u16) -> Vec<u8> {
    let mut out = vec![0xff, 0xd8, 0xff, 0xc0, 0x00, 0x11, 0x08];
    out.extend_from_slice(&height.to_be_bytes());
    out.extend_from_slice(&width.to_be_bytes());
    out.extend_from_slice(&[0x03, 0x01, 0x22, 0x00, 0x02, 0x11, 0x01, 0x03, 0x11, 0x01]);
    out.extend_from_slice(&[0xff, 0xd9]);
    out
}

fn encode_base64_std(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 {
            u32::from(chunk[1])
        } else {
            0
        };
        let b2 = if chunk.len() > 2 {
            u32::from(chunk[2])
        } else {
            0
        };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    out
}

fn write_executable(path: &std::path::Path, script: &str) {
    fs::write(path, script).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
    }
}

async fn recv_next_message_of_type(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
    expected_type: &str,
) -> Value {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some(expected_type) {
                        return val;
                    }
                }
                Some(Ok(Message::Binary(_))) | Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for {expected_type}: {other:?}"),
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {expected_type}"))
}

async fn recv_next_binary_frame(
    ws: &mut tokio_tungstenite::WebSocketStream<
        tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>,
    >,
) -> Vec<u8> {
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Binary(bytes))) => return bytes.to_vec(),
                Some(Ok(Message::Text(_))) | Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for binary frame: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for binary frame")
}

#[tokio::test]
async fn d21_s4_s5_android_bridge_streams_png_maps_input_blocks_injection_and_cleans_up() {
    let h = TestHarness::start("bridge-android").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-android-bin");
    let frame_file = tool_dir.join("frame.bin");
    let log_file = tool_dir.join("adb.log");
    let mut prefixed_png = b"[Warning] Multiple displays detected\n".to_vec();
    prefixed_png.extend_from_slice(&minimal_png(1080, 2400));
    fs::write(&frame_file, &prefixed_png).expect("write frame");

    let dump_file = tool_dir.join("dumpsys.txt");
    fs::write(&dump_file, "mDreamingLockscreen=false\n").expect("write dumpsys");
    let fake_adb = tool_dir.join("adb");
    let adb_script = format!(
        "#!/bin/sh\nif [ \"$3\" = \"exec-out\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$4\" = \"dumpsys\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
        frame_file.display(),
        dump_file.display(),
        log_file.display()
    );
    write_executable(&fake_adb, &adb_script);
    h.server
        .state()
        .batch3_state
        .live_surface_bridges
        .set_test_tool_path("adb", Some(fake_adb));

    let (missing_target_status, missing_target_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "android", "viewerMode": "docked" })),
    )
    .await;
    assert_eq!(
        missing_target_status,
        StatusCode::BAD_REQUEST,
        "{missing_target_body}"
    );

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5554",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (ts_port, ts_stop) = h.spawn_tailscale_ingress("phone.tailnet.ts.net").await;
    let (ro_token, _) = h.issue_mobile_token(
        "ro-android",
        "mobile:readonly",
        "phone.tailnet.ts.net",
        vec![h.allowed_project_id.clone()],
    );
    let (ro_ticket_status, ro_ticket_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&format!("Bearer {ro_token}")),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(ro_ticket_status, StatusCode::OK, "{ro_ticket_body}");
    assert_eq!(ro_ticket_body["canControl"].as_bool(), Some(false));
    let ro_ticket = ro_ticket_body["ticket"].as_str().expect("ro ticket");
    let mut ro_ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ro_ticket}"),
        Some("phone.tailnet.ts.net"),
        None,
        None,
    )
    .await
    .expect("ro ws");
    let ro_ready = recv_next_message_of_type(&mut ro_ws, "ready").await;
    assert_eq!(ro_ready["canControl"].as_bool(), Some(false));
    ro_ws
        .send(Message::Text(
            json!({
                "type": "control.claim",
                "requestId": "ro-claim-1",
                "expectedEpoch": ro_ready["controlEpoch"]
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send ro claim");
    let ro_err = recv_next_message_of_type(&mut ro_ws, "error").await;
    assert_eq!(ro_err["code"].as_str(), Some(LIVE_SURFACE_ERROR_FORBIDDEN));
    let _ = ro_ws.close(None).await;

    let (std_token, _) = h.issue_mobile_token(
        "std-android",
        "mobile:standard",
        "phone.tailnet.ts.net",
        vec![h.allowed_project_id.clone()],
    );
    let (std_ticket_status, std_ticket_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&format!("Bearer {std_token}")),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(std_ticket_status, StatusCode::OK, "{std_ticket_body}");
    let std_ticket = std_ticket_body["ticket"].as_str().expect("std ticket");
    let mut ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={std_ticket}"),
        Some("phone.tailnet.ts.net"),
        None,
        None,
    )
    .await
    .expect("std ws");
    let ready = recv_next_message_of_type(&mut ws, "ready").await;
    let frame_bytes = recv_next_binary_frame(&mut ws).await;
    let (hdr, payload) = decode_live_surface_frame(&frame_bytes).expect("decode afls png");
    assert_eq!(hdr.codec, LiveSurfaceFrameCodec::Png);
    assert_eq!((hdr.width, hdr.height), (1080, 2400));
    assert!(payload.starts_with(b"\x89PNG\r\n\x1a\n"));

    ws.send(Message::Text(
        json!({
            "type": "control.claim",
            "requestId": "claim-android",
            "expectedEpoch": ready["controlEpoch"]
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("claim");
    let ctrl = recv_next_message_of_type(&mut ws, "control.changed").await;
    let epoch = ctrl["controlEpoch"].as_u64().expect("epoch");

    for (input_id, action, expected_accepted, expected_reason) in [
        (
            "tap-1",
            json!({ "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }),
            true,
            None,
        ),
        (
            "swipe-1",
            json!({
                "kind": "swipe",
                "start": { "x": 0.25, "y": 0.75 },
                "end": { "x": 0.25, "y": 0.25 },
                "durationMs": 300
            }),
            true,
            None,
        ),
        (
            "key-back",
            json!({ "kind": "key", "key": "back" }),
            true,
            None,
        ),
        (
            "key-home",
            json!({ "kind": "key", "key": "home" }),
            true,
            None,
        ),
        (
            "key-enter",
            json!({ "kind": "key", "key": "enter" }),
            true,
            None,
        ),
        (
            "text-ok",
            json!({ "kind": "text", "text": "hello world" }),
            true,
            None,
        ),
        (
            "text-inject",
            json!({ "kind": "text", "text": "a;id" }),
            false,
            Some("invalid_input"),
        ),
    ] {
        ws.send(Message::Text(
            json!({
                "type": "input",
                "inputId": input_id,
                "controlEpoch": epoch,
                "isComposing": false,
                "action": action
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send input");
        let ack = recv_next_message_of_type(&mut ws, "input.ack").await;
        assert_eq!(ack["accepted"].as_bool(), Some(expected_accepted), "{ack}");
        assert_eq!(ack["reasonCode"].as_str(), expected_reason, "{ack}");
    }

    let log_text = fs::read_to_string(&log_file).expect("read adb log");
    assert!(
        log_text.contains("-s emulator-5554 shell input tap 540 1200"),
        "{log_text}"
    );
    assert!(
        log_text.contains("-s emulator-5554 shell input swipe 270 1799 270 600 300"),
        "{log_text}"
    );
    assert!(log_text.contains("keyevent KEYCODE_BACK"), "{log_text}");
    assert!(log_text.contains("keyevent KEYCODE_HOME"), "{log_text}");
    assert!(log_text.contains("keyevent KEYCODE_ENTER"), "{log_text}");
    assert!(log_text.contains("text hello%sworld"), "{log_text}");
    assert!(!log_text.contains("a;id"), "{log_text}");

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surface_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let ended = recv_next_message_of_type(&mut ws, "ended").await;
    assert_eq!(ended["surfaceId"].as_str(), Some(surface_id.as_str()));

    let _ = ts_stop.send(true);
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_s4_s5_ios_bridge_streams_jpeg_rejects_back_and_blocks_unsafe_udid() {
    if std::env::var_os("AF_LIVE_IOS_SECRET_CHILD").as_deref() != Some(std::ffi::OsStr::new("1")) {
        let iso_root = temp_dir("bridge-ios-secret-env");
        let child_home = iso_root.join("home");
        let cred_file = iso_root.join("cred.txt");
        fs::create_dir_all(&child_home).expect("child home");
        fs::write(&cred_file, "synthetic-cred-token\n").expect("write cred file");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cred_file, fs::Permissions::from_mode(0o600))
                .expect("chmod cred file");
        }
        let exe = std::env::current_exe().expect("current test exe");
        let output = std::process::Command::new(exe)
            .args([
                "--exact",
                "live_surface_e2e::d21_s4_s5_ios_bridge_streams_jpeg_rejects_back_and_blocks_unsafe_udid",
                "--nocapture",
            ])
            .env("AF_LIVE_IOS_SECRET_CHILD", "1")
            .env("AFDESK_TOKEN", "synthetic-secret-token-5273")
            .env("CODEDEN_GIT_CREDENTIAL_FILE", &cred_file)
            .env("HOME", &child_home)
            .output()
            .expect("spawn isolated ios secret-env child test");
        let _ = fs::remove_dir_all(&iso_root);
        assert!(
            output.status.success(),
            "child test failed ({}):\nstdout:\n{}\nstderr:\n{}",
            output.status,
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    assert!(
        std::env::var_os("AFDESK_TOKEN").is_some(),
        "AFDESK_TOKEN must be present in child test parent env"
    );
    assert!(
        std::env::var_os("CODEDEN_GIT_CREDENTIAL_FILE").is_some(),
        "CODEDEN_GIT_CREDENTIAL_FILE must be present in child test parent env"
    );

    let h = TestHarness::start("bridge-ios").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-ios-bin");
    let frame_file = tool_dir.join("ios.jpg");
    let xcrun_log = tool_dir.join("xcrun.log");
    let idb_log = tool_dir.join("idb.log");
    fs::write(&frame_file, minimal_jpeg(1179, 2556)).expect("write jpeg");

    let udid = "12345678-1234-4234-8234-1234567890ab";
    let fake_xcrun = tool_dir.join("xcrun");
    write_executable(
        &fake_xcrun,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"--find\" ]; then exit 0; fi\nif [ \"$2\" = \"list\" ] && [ \"$3\" = \"devices\" ]; then\n  printf '{{\"devices\":{{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{{\"udid\":\"{udid}\",\"state\":\"Booted\",\"isAvailable\":true,\"deviceTypeIdentifier\":\"com.apple.CoreSimulator.SimDeviceType.iPhone-16\"}}]}}}}'\n  exit 0\nfi\nif [ \"$2\" = \"list\" ] && [ \"$3\" = \"devicetypes\" ]; then\n  printf '{{\"devicetypes\":[{{\"identifier\":\"com.apple.CoreSimulator.SimDeviceType.iPhone-16\",\"bundlePath\":\"{}\"}}]}}'\n  exit 0\nfi\nif [ \"$1\" = \"simctl\" ] && [ \"$2\" = \"io\" ] && [ \"$4\" = \"screenshot\" ] && [ \"$5\" = \"--type=jpeg\" ]; then\n  out=\"$6\"\n  if [ -z \"$out\" ] || [ \"$out\" = \"-\" ]; then\n    echo \"unexpected stdout target\" >&2\n    exit 2\n  fi\n  cp \"{}\" \"$out\"\n  exit 0\nfi\nexit 1\n",
            xcrun_log.display(),
            tool_dir.display(),
            frame_file.display()
        ),
    );
    let fake_plutil = tool_dir.join("plutil");
    write_executable(
        &fake_plutil,
        "#!/bin/sh\nprintf '{\"capabilities\":{\"displays\":[{\"scale\":3.0}]}}'\nexit 0\n",
    );
    let fake_idb = tool_dir.join("idb");
    write_executable(
        &fake_idb,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            idb_log.display()
        ),
    );
    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("xcrun", Some(fake_xcrun));
    bridges.set_test_tool_path("plutil", Some(fake_plutil));
    bridges.set_test_tool_path("idb", Some(fake_idb));

    let (unsafe_status, unsafe_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "ios",
            "targetId": "sim-not-a-uuid",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(unsafe_status, StatusCode::BAD_REQUEST, "{unsafe_body}");
    assert!(!xcrun_log.exists());

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "ios",
            "targetId": "booted",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();
    assert_eq!(created["state"].as_str(), Some("starting"));

    let (dup_status, dup_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "ios",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(dup_status, StatusCode::CONFLICT, "{dup_body}");
    assert_eq!(dup_body["error"]["code"].as_str(), Some("in_use"));

    let (_, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("ios ws");
    let ready = recv_next_message_of_type(&mut ws, "ready").await;
    assert_eq!(ready["state"].as_str(), Some("starting"));
    let mut saw_live = false;
    let mut frame_bytes_opt = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !saw_live || frame_bytes_opt.is_none() {
            match ws.next().await {
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some("state") {
                        assert_eq!(val["state"].as_str(), Some("live"), "{val}");
                        saw_live = true;
                    }
                }
                Some(Ok(Message::Binary(bytes))) => {
                    frame_bytes_opt = Some(bytes.to_vec());
                }
                Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for ios live frame: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for ios live frame");
    let frame_bytes = frame_bytes_opt.expect("frame bytes");
    let (hdr, _) = decode_live_surface_frame(&frame_bytes).expect("decode afls jpeg");
    assert_eq!(hdr.codec, LiveSurfaceFrameCodec::Jpeg);
    assert_eq!((hdr.width, hdr.height), (1179, 2556));

    ws.send(Message::Text(
        json!({
            "type": "control.claim",
            "requestId": "claim-ios",
            "expectedEpoch": ready["controlEpoch"]
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("claim");
    let ctrl = recv_next_message_of_type(&mut ws, "control.changed").await;
    let epoch = ctrl["controlEpoch"].as_u64().expect("epoch");

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "ios-back",
            "controlEpoch": epoch,
            "isComposing": false,
            "action": { "kind": "key", "key": "back" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send back");
    let back_ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(back_ack["accepted"].as_bool(), Some(false));
    assert_eq!(back_ack["reasonCode"].as_str(), Some("unsupported_action"));

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "ios-tap",
            "controlEpoch": epoch,
            "isComposing": false,
            "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send tap");
    let tap_ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(tap_ack["accepted"].as_bool(), Some(true), "{tap_ack}");

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "ios-home",
            "controlEpoch": epoch,
            "isComposing": false,
            "action": { "kind": "key", "key": "home" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send home");
    let home_ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(home_ack["accepted"].as_bool(), Some(true), "{home_ack}");

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "ios-text-bad",
            "controlEpoch": epoch,
            "isComposing": false,
            "action": { "kind": "text", "text": "bad\u{0000}text" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send bad text");
    let bad_text_ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(bad_text_ack["accepted"].as_bool(), Some(false));
    assert_eq!(bad_text_ack["reasonCode"].as_str(), Some("invalid_input"));

    ws.send(Message::Text(
        json!({
            "type": "input",
            "inputId": "ios-text-ok",
            "controlEpoch": epoch,
            "isComposing": false,
            "action": { "kind": "text", "text": "--safe" }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send ok text");
    let ok_text_ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(
        ok_text_ack["accepted"].as_bool(),
        Some(true),
        "{ok_text_ack}"
    );

    let idb_text = fs::read_to_string(&idb_log).expect("read idb log");
    assert!(
        idb_text.contains(&format!("ui tap --udid {udid} 196 426")),
        "{idb_text}"
    );
    assert!(
        idb_text.contains(&format!("ui text --udid {udid} -- --safe")),
        "{idb_text}"
    );
    assert!(
        idb_text.contains(&format!("ui button --udid {udid} HOME")),
        "{idb_text}"
    );

    let (arch_status, _) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/archive", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert!(arch_status.is_success(), "{arch_status}");
    let ended = recv_next_message_of_type(&mut ws, "ended").await;
    assert_eq!(ended["surfaceId"].as_str(), Some(surface_id.as_str()));

    if cfg!(target_os = "macos")
        && std::env::var_os("AFDESK_DISABLE_HOST_AXE").as_deref() != Some(std::ffi::OsStr::new("1"))
        && (af_desk_server::qa_tooling::is_executable_file(std::path::Path::new(
            "/opt/homebrew/bin/axe",
        )) || af_desk_server::qa_tooling::is_executable_file(std::path::Path::new(
            "/usr/local/bin/axe",
        )))
    {
        let ios_only_ctx = af_desk_server::capability::ProbeCtx::default()
            .with_live_browser_available(false)
            .with_live_android_available(false)
            .with_live_ios_available(true);
        assert_eq!(
            af_desk_server::capability::capability_state(
                af_desk_server::capability_status::Capability::LiveRemoteControl,
                &ios_only_ctx,
            ),
            af_desk_server::capability::State::Available
        );
    }

    let axe_log = tool_dir.join("axe.log");
    let axe_stdin_log = tool_dir.join("axe.stdin.log");
    let axe_env_leak_log = tool_dir.join("axe.env.leak");
    let fail_tap_once = tool_dir.join("fail-tap-once");
    let fake_axe = tool_dir.join("axe");
    write_executable(
        &fake_axe,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ -n \"${{AFDESK_TOKEN+x}}\" ]; then echo \"AFDESK_TOKEN\" >> \"{}\"; fi\nif [ -n \"${{CODEDEN_GIT_CREDENTIAL_FILE+x}}\" ]; then echo \"CODEDEN_GIT_CREDENTIAL_FILE\" >> \"{}\"; fi\nif [ \"$1\" = \"tap\" ] && [ -f \"{}\" ]; then\n  rm -f \"{}\"\n  echo \"Timed out creating the simulator remote automation session\" >&2\n  exit 1\nfi\nif [ \"$1\" = \"type\" ] && [ \"$2\" = \"--stdin\" ]; then\n  cat > \"{}\"\nfi\nexit 0\n",
            axe_log.display(),
            axe_env_leak_log.display(),
            axe_env_leak_log.display(),
            fail_tap_once.display(),
            fail_tap_once.display(),
            axe_stdin_log.display()
        ),
    );
    let missing_idb = tool_dir.join("missing-idb");
    bridges.set_test_tool_path("idb", Some(missing_idb));
    bridges.set_test_tool_path("axe", Some(fake_axe));
    assert!(bridges.ios_live_input_available());

    let access_fixture: Value = serde_json::from_str(ACCESS_AND_CAPS_FIXTURE).expect("fixture");
    let expected_lifecycle_forbidden =
        &access_fixture["projectScopedDeviceLifecycleForbiddenResponse"];
    let expected_lifecycle_status = StatusCode::from_u16(
        expected_lifecycle_forbidden["status"]
            .as_u64()
            .expect("status") as u16,
    )
    .expect("status code");
    let tailnet_host = "ios-axe.tailnet.ts.net";
    let (ts_port, ts_stop) = h.spawn_tailscale_ingress(tailnet_host).await;
    let (ro_token, _) = h.issue_mobile_token(
        "Readonly iOS",
        "mobile:readonly",
        tailnet_host,
        vec![h.foreign_project_id.clone()],
    );
    let (std_token, _) = h.issue_mobile_token(
        "Standard iOS",
        "mobile:standard",
        tailnet_host,
        vec![h.foreign_project_id.clone()],
    );
    let ro_auth = format!("Bearer {ro_token}");
    let std_auth = format!("Bearer {std_token}");

    let (ro_create_status, ro_create_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&ro_auth),
        Some(tailnet_host),
        None,
        Some(json!({
            "kind": "ios",
            "targetId": udid,
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(ro_create_status, StatusCode::FORBIDDEN, "{ro_create_body}");

    let (booted_status, booted_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({
            "kind": "ios",
            "targetId": "booted",
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(booted_status, expected_lifecycle_status, "{booted_body}");
    assert_eq!(booted_body["error"]["code"].as_str(), Some("forbidden"));
    assert_eq!(
        booted_body["error"]["message"].as_str(),
        Some("Project-scoped mobile sessions must specify an explicit booted iOS simulator UDID.")
    );

    let (axe_create_status, axe_created) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({
            "kind": "ios",
            "targetId": udid,
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(axe_create_status, StatusCode::CREATED, "{axe_created}");
    let axe_surface_id = axe_created["surfaceId"]
        .as_str()
        .expect("axe surfaceId")
        .to_string();

    let (_, axe_ticket_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/live-surfaces/{axe_surface_id}/ticket"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        Some(json!({})),
    )
    .await;
    let axe_ticket = axe_ticket_body["ticket"].as_str().expect("axe ticket");
    let mut axe_ws = ws_connect(
        ts_port,
        &format!("/ws/live-surface?surfaceId={axe_surface_id}&ticket={axe_ticket}"),
        Some(tailnet_host),
        None,
        None,
    )
    .await
    .expect("axe ios ws");
    let axe_ready = recv_next_message_of_type(&mut axe_ws, "ready").await;
    let mut axe_live_seen = axe_ready["state"].as_str() == Some("live");
    let mut axe_frame_seen = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !axe_live_seen || !axe_frame_seen {
            match axe_ws.next().await {
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some("state") {
                        assert_eq!(val["state"].as_str(), Some("live"), "{val}");
                        axe_live_seen = true;
                    }
                }
                Some(Ok(Message::Binary(_))) => {
                    axe_frame_seen = true;
                }
                Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for axe live frame: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for axe live frame");
    axe_ws
        .send(Message::Text(
            json!({
                "type": "control.claim",
                "requestId": "claim-ios-axe",
                "expectedEpoch": axe_ready["controlEpoch"]
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("claim axe");
    let axe_ctrl = recv_next_message_of_type(&mut axe_ws, "control.changed").await;
    let axe_epoch = axe_ctrl["controlEpoch"].as_u64().expect("axe epoch");

    for (input_id, action) in [
        ("axe-back", json!({ "kind": "key", "key": "back" })),
        (
            "axe-scroll",
            json!({ "kind": "scroll", "point": { "x": 0.5, "y": 0.5 }, "deltaX": 0.0, "deltaY": 10.0 }),
        ),
    ] {
        axe_ws
            .send(Message::Text(
                json!({
                    "type": "input",
                    "inputId": input_id,
                    "controlEpoch": axe_epoch,
                    "isComposing": false,
                    "action": action
                })
                .to_string()
                .into(),
            ))
            .await
            .expect("send unsupported axe input");
        let ack = recv_next_message_of_type(&mut axe_ws, "input.ack").await;
        assert_eq!(ack["accepted"].as_bool(), Some(false), "{ack}");
        assert_eq!(
            ack["reasonCode"].as_str(),
            Some("unsupported_action"),
            "{ack}"
        );
    }

    let secret_stdin_text = "--safe-stdin-value";
    for (input_id, action) in [
        (
            "axe-tap",
            json!({ "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }),
        ),
        (
            "axe-swipe",
            json!({
                "kind": "swipe",
                "start": { "x": 0.5, "y": 0.8 },
                "end": { "x": 0.5, "y": 0.2 },
                "durationMs": 350
            }),
        ),
        ("axe-home", json!({ "kind": "key", "key": "home" })),
        ("axe-enter", json!({ "kind": "key", "key": "enter" })),
        (
            "axe-text",
            json!({ "kind": "text", "text": secret_stdin_text }),
        ),
    ] {
        axe_ws
            .send(Message::Text(
                json!({
                    "type": "input",
                    "inputId": input_id,
                    "controlEpoch": axe_epoch,
                    "isComposing": false,
                    "action": action
                })
                .to_string()
                .into(),
            ))
            .await
            .expect("send axe input");
        let ack = recv_next_message_of_type(&mut axe_ws, "input.ack").await;
        assert_eq!(ack["accepted"].as_bool(), Some(true), "{ack}");
    }

    for (input_id, action) in [
        ("axe-text-empty", json!({ "kind": "text", "text": "" })),
        (
            "axe-text-non-ascii",
            json!({ "kind": "text", "text": "한글" }),
        ),
    ] {
        axe_ws
            .send(Message::Text(
                json!({
                    "type": "input",
                    "inputId": input_id,
                    "controlEpoch": axe_epoch,
                    "isComposing": false,
                    "action": action
                })
                .to_string()
                .into(),
            ))
            .await
            .expect("send invalid axe text");
        let ack = recv_next_message_of_type(&mut axe_ws, "input.ack").await;
        assert_eq!(ack["accepted"].as_bool(), Some(false), "{ack}");
        assert_eq!(ack["reasonCode"].as_str(), Some("invalid_input"), "{ack}");
    }

    fs::write(&fail_tap_once, b"1").expect("write fail-tap-once marker");
    axe_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "inputId": "axe-tap-fallback",
                "controlEpoch": axe_epoch,
                "isComposing": false,
                "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send fallback tap");
    let fallback_ack = recv_next_message_of_type(&mut axe_ws, "input.ack").await;
    assert_eq!(
        fallback_ack["accepted"].as_bool(),
        Some(true),
        "{fallback_ack}"
    );
    assert!(!fail_tap_once.exists());

    let axe_log_text = fs::read_to_string(&axe_log).expect("read axe log");
    assert!(
        axe_log_text.contains(&format!("tap -x 196 -y 426 --udid {udid}")),
        "{axe_log_text}"
    );
    assert!(
        axe_log_text.contains(&format!("touch -x 196 -y 426 --down --up --udid {udid}")),
        "{axe_log_text}"
    );
    assert!(
        axe_log_text.contains(&format!(
            "swipe --start-x 196 --start-y 681 --end-x 196 --end-y 170 --duration 0.350 --udid {udid}"
        )),
        "{axe_log_text}"
    );
    assert!(
        axe_log_text.contains(&format!("button home --udid {udid}")),
        "{axe_log_text}"
    );
    assert!(
        axe_log_text.contains(&format!("key 40 --udid {udid}")),
        "{axe_log_text}"
    );
    assert!(
        axe_log_text.contains(&format!("type --stdin --udid {udid}")),
        "{axe_log_text}"
    );
    assert!(!axe_log_text.contains(secret_stdin_text), "{axe_log_text}");
    let axe_stdin_text = fs::read_to_string(&axe_stdin_log).expect("read axe stdin log");
    assert_eq!(axe_stdin_text, secret_stdin_text);
    assert!(
        !axe_env_leak_log.exists(),
        "secret env leaked to axe: {}",
        fs::read_to_string(&axe_env_leak_log).unwrap_or_default()
    );

    bridges.set_test_tool_path("axe", Some(tool_dir.join("missing-axe")));
    assert!(!bridges.ios_live_input_available());
    axe_ws
        .send(Message::Text(
            json!({
                "type": "input",
                "inputId": "axe-missing",
                "controlEpoch": axe_epoch,
                "isComposing": false,
                "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send missing helper tap");
    let missing_ack = recv_next_message_of_type(&mut axe_ws, "input.ack").await;
    assert_eq!(
        missing_ack["accepted"].as_bool(),
        Some(false),
        "{missing_ack}"
    );
    assert_eq!(
        missing_ack["reasonCode"].as_str(),
        Some("unsupported_action"),
        "{missing_ack}"
    );

    let (del_axe_status, _) = http_json(
        ts_port,
        Method::DELETE,
        &format!("/api/live-surfaces/{axe_surface_id}"),
        Some(&std_auth),
        Some(tailnet_host),
        None,
        None,
    )
    .await;
    assert_eq!(del_axe_status, StatusCode::OK);
    let _ = ts_stop.send(true);

    let xcrun_text = fs::read_to_string(&xcrun_log).expect("read xcrun log");
    let prefix = format!("simctl io {udid} screenshot --type=jpeg ");
    let frame_arg = xcrun_text
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .expect("screenshot invocation logged");
    assert_ne!(frame_arg, "-");
    let logged_frame_path = PathBuf::from(frame_arg);
    assert!(
        logged_frame_path.starts_with(std::env::temp_dir()),
        "{logged_frame_path:?}"
    );
    let capture_dir = logged_frame_path
        .parent()
        .expect("capture dir parent")
        .to_path_buf();
    let mut cleaned = false;
    for _ in 0..40 {
        if !capture_dir.exists() {
            cleaned = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        cleaned,
        "capture temp dir was not removed: {}",
        capture_dir.display()
    );

    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_ios_bridge_never_reuses_stale_frame_and_cleans_temp_dir() {
    let h = TestHarness::start("bridge-ios-stale").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-ios-stale-bin");
    let frame_file = tool_dir.join("ios.jpg");
    let count_file = tool_dir.join("count.txt");
    let existed_log = tool_dir.join("existed.log");
    let xcrun_log = tool_dir.join("xcrun.log");
    fs::write(&frame_file, minimal_jpeg(1179, 2556)).expect("write jpeg");

    let udid = "12345678-1234-4234-8234-1234567890ab";
    let fake_xcrun = tool_dir.join("xcrun");
    write_executable(
        &fake_xcrun,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"--find\" ]; then exit 0; fi\nif [ \"$2\" = \"list\" ] && [ \"$3\" = \"devices\" ]; then\n  printf '{{\"devices\":{{\"com.apple.CoreSimulator.SimRuntime.iOS-18-0\":[{{\"udid\":\"{udid}\",\"state\":\"Booted\",\"isAvailable\":true,\"deviceTypeIdentifier\":\"com.apple.CoreSimulator.SimDeviceType.iPhone-16\"}}]}}}}'\n  exit 0\nfi\nif [ \"$1\" = \"simctl\" ] && [ \"$2\" = \"io\" ] && [ \"$4\" = \"screenshot\" ] && [ \"$5\" = \"--type=jpeg\" ]; then\n  out=\"$6\"\n  if [ -z \"$out\" ] || [ \"$out\" = \"-\" ]; then\n    echo \"unexpected stdout target\" >&2\n    exit 2\n  fi\n  n=$(cat \"{}\" 2>/dev/null || echo 0)\n  n=$((n + 1))\n  printf '%s' \"$n\" > \"{}\"\n  if [ \"$n\" -eq 1 ]; then\n    cp \"{}\" \"$out\"\n  else\n    if [ -e \"$out\" ]; then\n      printf 'exists\\n' >> \"{}\"\n    else\n      printf 'missing\\n' >> \"{}\"\n    fi\n    if [ \"$n\" -gt 3 ]; then\n      exec sleep 5\n    fi\n  fi\n  exit 0\nfi\nexit 1\n",
            xcrun_log.display(),
            count_file.display(),
            count_file.display(),
            frame_file.display(),
            existed_log.display(),
            existed_log.display(),
        ),
    );
    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("xcrun", Some(fake_xcrun));

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "ios",
            "targetId": udid,
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (_, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("ios ws");
    let _ready = recv_next_message_of_type(&mut ws, "ready").await;

    let mut saw_live = false;
    let mut first_frame_hdr: Option<LiveSurfaceFrameHeader> = None;
    let mut binary_frames = 0usize;
    let mut acked = false;
    let mut saw_reconnecting = false;
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Binary(bytes))) => {
                    binary_frames += 1;
                    assert_eq!(
                        binary_frames, 1,
                        "stale frame must not be re-emitted after empty capture"
                    );
                    let (hdr, _) = decode_live_surface_frame(&bytes).expect("decode afls jpeg");
                    assert_eq!(hdr.codec, LiveSurfaceFrameCodec::Jpeg);
                    first_frame_hdr = Some(hdr);
                }
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some("state") {
                        match val["state"].as_str() {
                            Some("live") => saw_live = true,
                            Some("reconnecting") => {
                                assert_eq!(
                                    val["reasonCode"].as_str(),
                                    Some("invalid_frame"),
                                    "{val}"
                                );
                                saw_reconnecting = true;
                                break;
                            }
                            _ => {}
                        }
                    }
                }
                Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item: {other:?}"),
            }
            if !acked
                && saw_live
                && let Some(hdr) = first_frame_hdr.as_ref()
            {
                ws.send(Message::Text(
                    json!({
                        "type": "frame.ack",
                        "generation": hdr.generation,
                        "frameSeq": hdr.frame_seq
                    })
                    .to_string()
                    .into(),
                ))
                .await
                .expect("send frame.ack");
                acked = true;
            }
        }
    })
    .await
    .expect("timed out waiting for invalid_frame reconnecting state");

    assert!(saw_live);
    assert!(acked);
    assert!(saw_reconnecting);
    assert_eq!(binary_frames, 1);

    let existed = fs::read_to_string(&existed_log).expect("read existed log");
    let lines: Vec<&str> = existed.lines().collect();
    assert!(!lines.is_empty());
    assert!(
        lines.iter().all(|line| *line == "missing"),
        "expected missing frame before each retry, got: {lines:?}"
    );

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surface_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let _ended = recv_next_message_of_type(&mut ws, "ended").await;

    let xcrun_text = fs::read_to_string(&xcrun_log).expect("read xcrun log");
    let prefix = format!("simctl io {udid} screenshot --type=jpeg ");
    let frame_arg = xcrun_text
        .lines()
        .find_map(|line| line.strip_prefix(&prefix))
        .expect("screenshot invocation logged");
    assert_ne!(frame_arg, "-");
    let capture_dir = PathBuf::from(frame_arg)
        .parent()
        .expect("capture dir parent")
        .to_path_buf();
    let mut cleaned = false;
    for _ in 0..40 {
        if !capture_dir.exists() {
            cleaned = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        cleaned,
        "capture temp dir was not removed: {}",
        capture_dir.display()
    );

    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_s4_s5_chrome_fake_cdp_streams_frames_emits_live_state_and_dispatches_input() {
    let h = TestHarness::start("bridge-chrome").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-chrome-bin");
    let cdp_listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .await
        .expect("bind fake cdp");
    let cdp_port = cdp_listener.local_addr().expect("cdp addr").port();
    let cdp_methods = Arc::new(Mutex::new(Vec::<Value>::new()));
    let cdp_methods_bg = Arc::clone(&cdp_methods);
    let png_b64 = encode_base64_std(&minimal_png(1280, 800));
    let sensitive_mode = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let sensitive_mode_bg = Arc::clone(&sensitive_mode);
    let cdp_task = tokio::spawn(async move {
        let Ok((stream, _)) = cdp_listener.accept().await else {
            return;
        };
        let Ok(mut ws) = tokio_tungstenite::accept_async(stream).await else {
            return;
        };
        while let Some(Ok(Message::Text(txt))) = ws.next().await {
            let Ok(req) = serde_json::from_str::<Value>(&txt) else {
                continue;
            };
            let id = req["id"].clone();
            let method = req["method"].as_str().unwrap_or("");
            if method.starts_with("Input.") || method.starts_with("Page.navigate") {
                cdp_methods_bg.lock().expect("lock").push(req.clone());
            }
            let result = match method {
                "Target.getTargets" => json!({
                    "targetInfos": [{
                        "targetId": "page-1",
                        "type": "page",
                        "url": "about:blank",
                        "title": "Fake"
                    }]
                }),
                "Target.attachToTarget" => json!({ "sessionId": "cdp-sess-1" }),
                "Page.captureScreenshot" => json!({ "data": png_b64 }),
                "Page.getNavigationHistory" => json!({
                    "currentIndex": 1,
                    "entries": [
                        { "id": 10, "url": "https://example.test/prev" },
                        { "id": 11, "url": "https://example.test/home" }
                    ]
                }),
                "Page.getFrameTree" => json!({
                    "frameTree": { "frame": { "id": "frame-1" } }
                }),
                "Page.createIsolatedWorld" => json!({ "executionContextId": 1 }),
                "Runtime.evaluate" => {
                    let expr = req["params"]["expression"].as_str().unwrap_or("");
                    if expr.contains("sensitiveFields") {
                        let is_sens = sensitive_mode_bg.load(Ordering::Acquire);
                        json!({
                            "result": {
                                "value": {
                                    "url": if is_sens { "https://accounts.google.com/signin" } else { "https://example.test/home" },
                                    "title": "Fake",
                                    "text": "",
                                    "html": "",
                                    "dpr": 1.0,
                                    "sensitiveFields": [],
                                    "liveBoxes": if is_sens {
                                        json!([{ "x": 10.0, "y": 10.0, "width": 100.0, "height": 30.0 }])
                                    } else {
                                        json!([])
                                    }
                                }
                            }
                        })
                    } else if expr.contains("location.href") {
                        json!({ "result": { "value": { "url": "https://example.test/home", "title": "Fake" } } })
                    } else {
                        json!({ "result": { "value": "complete" } })
                    }
                }
                _ => json!({}),
            };
            let resp = json!({ "id": id, "result": result });
            if ws
                .send(Message::Text(resp.to_string().into()))
                .await
                .is_err()
            {
                break;
            }
        }
    });

    let fake_chrome = tool_dir.join("fake-chromium");
    write_executable(
        &fake_chrome,
        &format!(
            "#!/bin/sh\nPROFILE=\"\"\nfor arg in \"$@\"; do\n  case \"$arg\" in\n    --user-data-dir=*) PROFILE=\"${{arg#--user-data-dir=}}\" ;;\n  esac\ndone\nprintf '{cdp_port}\\n/devtools/browser/fake-cdp-1\\n' > \"$PROFILE/DevToolsActivePort\"\nexec sleep 60\n"
        ),
    );
    h.server.set_test_live_browser_bin(None).await;
    let (unavail_status, unavail_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({ "kind": "chrome" })),
    )
    .await;
    assert_eq!(
        unavail_status,
        StatusCode::SERVICE_UNAVAILABLE,
        "{unavail_body}"
    );
    assert_eq!(
        unavail_body["error"]["code"].as_str(),
        Some("capability_unavailable")
    );

    h.server.set_test_live_browser_bin(Some(fake_chrome)).await;
    for bad_url in [
        "javascript:alert(1)",
        "file:///etc/passwd",
        "http://169.254.169.254/latest/meta-data/",
    ] {
        let (bad_status, bad_body) = http_json(
            h.server.port(),
            Method::POST,
            &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
            Some(&owner_auth),
            None,
            None,
            Some(json!({ "kind": "chrome", "url": bad_url })),
        )
        .await;
        assert_eq!(bad_status, StatusCode::BAD_REQUEST, "{bad_url}: {bad_body}");
    }

    let (snap_status, snap_body) = http_json(
        h.server.port(),
        Method::GET,
        "/api/snapshot",
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(snap_status, StatusCode::OK);
    assert_eq!(
        snap_body["capabilities"]["items"]["live.chrome"]["state"].as_str(),
        Some("available")
    );
    assert_eq!(
        snap_body["capabilities"]["items"]["live.surface"]["state"].as_str(),
        Some("available")
    );
    assert_eq!(
        snap_body["capabilities"]["items"]["live.remote_control"]["state"].as_str(),
        Some("available")
    );

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "chrome",
            "viewerMode": "docked",
            "maxFps": 10,
            "url": "https://example.test/home"
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (_, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("chrome ws");
    let ready = recv_next_message_of_type(&mut ws, "ready").await;
    assert_eq!(ready["state"].as_str(), Some("starting"));
    let mut saw_live = false;
    let mut frame_bytes_opt = None;
    tokio::time::timeout(Duration::from_secs(5), async {
        while !saw_live || frame_bytes_opt.is_none() {
            match ws.next().await {
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some("state") {
                        assert_eq!(val["state"].as_str(), Some("live"), "{val}");
                        saw_live = true;
                    }
                }
                Some(Ok(Message::Binary(bytes))) => {
                    frame_bytes_opt = Some(bytes.to_vec());
                }
                Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for chrome live frame: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for chrome live frame");
    let frame_bytes = frame_bytes_opt.expect("frame bytes");
    let (hdr, _) = decode_live_surface_frame(&frame_bytes).expect("decode afls chrome png");
    assert_eq!(hdr.codec, LiveSurfaceFrameCodec::Png);
    assert_eq!((hdr.width, hdr.height), (1280, 800));

    let slot = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&surface_id)
        .expect("chrome slot");
    slot.transition_state(LiveSurfaceState::Reconnecting, None, None, None, false)
        .expect("transition to reconnecting");
    let live_ev = recv_next_message_of_type(&mut ws, "state").await;
    assert_eq!(live_ev["state"].as_str(), Some("reconnecting"));
    let back_live = recv_next_message_of_type(&mut ws, "state").await;
    assert_eq!(back_live["state"].as_str(), Some("live"));

    ws.send(Message::Text(
        json!({
            "type": "control.claim",
            "requestId": "claim-chrome",
            "expectedEpoch": ready["controlEpoch"]
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("claim");
    let ctrl = recv_next_message_of_type(&mut ws, "control.changed").await;
    let epoch = ctrl["controlEpoch"].as_u64().expect("epoch");

    for (id, action) in [
        (
            "c-tap",
            json!({ "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }),
        ),
        (
            "c-scroll",
            json!({ "kind": "scroll", "point": { "x": 0.5, "y": 0.5 }, "deltaX": 0.0, "deltaY": 120.0 }),
        ),
        ("c-text", json!({ "kind": "text", "text": "hello chrome" })),
        ("c-enter", json!({ "kind": "key", "key": "enter" })),
        ("c-back", json!({ "kind": "key", "key": "back" })),
        ("c-home", json!({ "kind": "key", "key": "home" })),
    ] {
        ws.send(Message::Text(
            json!({
                "type": "input",
                "inputId": id,
                "controlEpoch": epoch,
                "isComposing": false,
                "action": action
            })
            .to_string()
            .into(),
        ))
        .await
        .expect("send chrome input");
        let ack = recv_next_message_of_type(&mut ws, "input.ack").await;
        assert_eq!(ack["accepted"].as_bool(), Some(true), "{ack}");
    }

    let seen: Vec<String> = cdp_methods
        .lock()
        .expect("lock")
        .iter()
        .filter_map(|v| v["method"].as_str().map(ToString::to_string))
        .collect();
    assert!(
        seen.iter().any(|m| m == "Input.dispatchMouseEvent"),
        "{seen:?}"
    );
    assert!(seen.iter().any(|m| m == "Input.insertText"), "{seen:?}");
    assert!(
        seen.iter().any(|m| m == "Input.dispatchKeyEvent"),
        "{seen:?}"
    );
    assert!(
        seen.iter().any(|m| m == "Page.navigateToHistoryEntry"),
        "{seen:?}"
    );
    assert!(seen.iter().any(|m| m == "Page.navigate"), "{seen:?}");

    sensitive_mode.store(true, Ordering::Release);
    let redacted_ev = loop {
        let ev = recv_next_message_of_type(&mut ws, "state").await;
        if ev["reasonCode"].as_str() == Some(LIVE_SURFACE_ERROR_SENSITIVE_SCREEN) {
            break ev;
        }
    };
    assert_eq!(redacted_ev["state"].as_str(), Some("paused"));

    sensitive_mode.store(false, Ordering::Release);
    let resumed_ev = loop {
        let ev = recv_next_message_of_type(&mut ws, "state").await;
        if ev["state"].as_str() == Some("live") {
            break ev;
        }
    };
    assert_eq!(resumed_ev["state"].as_str(), Some("live"));
    let resumed_frame = recv_next_binary_frame(&mut ws).await;
    assert!(decode_live_surface_frame(&resumed_frame).is_ok());

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surface_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let ended = recv_next_message_of_type(&mut ws, "ended").await;
    assert_eq!(ended["surfaceId"].as_str(), Some(surface_id.as_str()));

    cdp_task.abort();
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_r2_paused_connected_viewer_survives_idle_timeout() {
    let mgr = Arc::new(LiveSurfaceSessionManager::with_timeouts(
        Duration::from_millis(60),
        Duration::from_secs(30),
    ));
    let created = mgr
        .create_surface(
            "sess-paused",
            serde_json::from_value(json!({ "kind": "chrome" })).expect("req"),
            true,
        )
        .expect("create");
    let slot = mgr.get_slot(&created.surface_id).expect("slot");
    let mut viewer = mgr
        .register_viewer(
            &slot,
            "local",
            true,
            LiveSurfaceViewerMode::Docked,
            Some(10),
            None,
        )
        .expect("viewer");
    mgr.set_viewer_paused(&slot, &mut viewer, true, None)
        .expect("pause");
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(mgr.get_slot(&created.surface_id).is_some());
    assert_eq!(slot.current_state(), LiveSurfaceState::Paused);
    mgr.unregister_viewer(&slot, &viewer.viewer_id);
    tokio::time::sleep(Duration::from_millis(160)).await;
    assert!(mgr.get_slot(&created.surface_id).is_none());
    mgr.shutdown().await;
}

#[tokio::test]
async fn d21_r3_error_releases_device_claim_and_inspection_failure_fails_closed() {
    let h = TestHarness::start("d21-r3-fail-closed").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("d21-r3-adb");
    let frame_file = tool_dir.join("frame.png");
    fs::write(&frame_file, minimal_png(720, 1280)).expect("write frame");
    let fake_adb = tool_dir.join("adb");
    write_executable(
        &fake_adb,
        &format!(
            "#!/bin/sh\nif [ \"$4\" = \"dumpsys\" ]; then\n  exit 1\nfi\nif [ \"$3\" = \"exec-out\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
            frame_file.display()
        ),
    );
    h.server
        .state()
        .batch3_state
        .live_surface_bridges
        .set_test_tool_path("adb", Some(fake_adb));

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5590",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (_, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws");
    let _ready = recv_next_message_of_type(&mut ws, "ready").await;
    let mut saw_binary = false;
    let mut saw_error = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(6);
    while tokio::time::Instant::now() < deadline {
        match tokio::time::timeout(Duration::from_millis(500), ws.next()).await {
            Ok(Some(Ok(Message::Binary(_)))) => {
                saw_binary = true;
                break;
            }
            Ok(Some(Ok(Message::Text(txt)))) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt)
                    && val["type"].as_str() == Some("state")
                    && val["state"].as_str() == Some("error")
                {
                    saw_error = true;
                    break;
                }
            }
            Ok(Some(Ok(Message::Close(_)))) | Ok(None) => break,
            _ => {}
        }
    }
    assert!(!saw_binary, "frame must not publish when dumpsys fails");
    assert!(
        saw_error,
        "expected error state after repeated dumpsys failures"
    );

    let (recreate_status, recreate_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5590",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(recreate_status, StatusCode::CREATED, "{recreate_body}");

    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn d21_r4_forced_pause_auto_recovers_while_only_viewer_is_backgrounded() {
    let h = TestHarness::start("d21-r4-forced-pause-bg").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("d21-r4-adb");
    let frame_file = tool_dir.join("frame.png");
    let dump_file = tool_dir.join("dumpsys.txt");
    let dump_tmp = tool_dir.join("dumpsys.tmp");
    fs::write(&frame_file, minimal_png(720, 1280)).expect("write frame");
    fs::write(&dump_file, "mDreamingLockscreen=false\n").expect("write clean dumpsys");
    let fake_adb = tool_dir.join("adb");
    write_executable(
        &fake_adb,
        &format!(
            "#!/bin/sh\nif [ \"$4\" = \"dumpsys\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"exec-out\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
            dump_file.display(),
            frame_file.display()
        ),
    );
    h.server
        .state()
        .batch3_state
        .live_surface_bridges
        .set_test_tool_path("adb", Some(fake_adb));

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5591",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();
    let slot = h
        .server
        .state()
        .batch3_state
        .live_surfaces
        .get_slot(&surface_id)
        .expect("slot");

    let (_, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws");
    let _ready = recv_next_message_of_type(&mut ws, "ready").await;
    let first_frame = recv_next_binary_frame(&mut ws).await;
    let (first_hdr, _) = decode_live_surface_frame(&first_frame).expect("decode initial frame");

    fs::write(
        &dump_tmp,
        "mCurrentFocus=Window{abc123 u0 com.example.auth/LoginActivity}\nWindow{abc123 u0 com.example.auth/LoginActivity}:\n  mAttrs={(0,0)(fillxfill) fl=SECURE}\n",
    )
    .expect("write sensitive tmp");
    fs::rename(&dump_tmp, &dump_file).expect("rename sensitive dumpsys");

    let paused_ev = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let ev = recv_next_message_of_type(&mut ws, "state").await;
            if ev["state"].as_str() == Some("paused") {
                return ev;
            }
        }
    })
    .await
    .expect("timed out waiting for paused state");
    assert_eq!(
        paused_ev["pauseReason"].as_str(),
        Some("sensitive_screen"),
        "{paused_ev}"
    );
    let paused_gen = paused_ev["generation"].as_u64().expect("paused gen");

    ws.send(Message::Text(
        json!({ "type": "pause", "reason": "backgrounded" })
            .to_string()
            .into(),
    ))
    .await
    .expect("send backgrounded pause");

    let pause_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    loop {
        let hint = slot.capture_hint();
        if hint.connected_viewers == 1 && hint.active_viewers == 0 && hint.server_forced_pause {
            break;
        }
        assert!(
            tokio::time::Instant::now() < pause_deadline,
            "viewer pause did not apply: {hint:?}"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    fs::write(&dump_tmp, "mDreamingLockscreen=false\n").expect("write clean tmp");
    fs::rename(&dump_tmp, &dump_file).expect("rename clean dumpsys");

    let live_ev = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            match ws.next().await {
                Some(Ok(Message::Text(txt))) => {
                    let val: Value = serde_json::from_str(&txt).expect("parse ws json");
                    if val["type"].as_str() == Some("state")
                        && val["state"].as_str() == Some("live")
                    {
                        return val;
                    }
                }
                Some(Ok(Message::Binary(_))) => {
                    panic!("received binary frame while viewer was still paused");
                }
                Some(Ok(Message::Ping(_))) => continue,
                other => panic!("unexpected ws item waiting for live state: {other:?}"),
            }
        }
    })
    .await
    .expect("timed out waiting for auto live broadcast");
    let live_gen = live_ev["generation"].as_u64().expect("live gen");
    assert!(
        live_gen > paused_gen,
        "expected generation bump on clear: paused={paused_gen}, live={live_gen}"
    );

    ws.send(Message::Text(
        json!({ "type": "resume" }).to_string().into(),
    ))
    .await
    .expect("send resume");

    let resumed_frame = recv_next_binary_frame(&mut ws).await;
    let (resumed_hdr, payload) =
        decode_live_surface_frame(&resumed_frame).expect("decode resumed frame");
    assert_eq!(resumed_hdr.codec, LiveSurfaceFrameCodec::Png);
    assert_eq!((resumed_hdr.width, resumed_hdr.height), (720, 1280));
    assert!(payload.starts_with(b"\x89PNG\r\n\x1a\n"));
    assert!(
        resumed_hdr.generation >= live_gen && resumed_hdr.generation > first_hdr.generation,
        "expected new generation frame: first={}, live={}, resumed={}",
        first_hdr.generation,
        live_gen,
        resumed_hdr.generation
    );

    let _ = ws.close(None).await;
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn windowless_android_avd_boots_streams_dedupes_and_preserves_device_on_close_e2e() {
    let h = TestHarness::start("bridge-android-avd").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-android-avd-bin");
    let frame_file = tool_dir.join("frame.bin");
    let dump_file = tool_dir.join("dumpsys.txt");
    let emu_log = tool_dir.join("emu.log");
    let adb_log = tool_dir.join("adb.log");
    let booted_marker = tool_dir.join("booted");
    fs::write(&frame_file, minimal_png(1080, 2400)).expect("write frame");
    fs::write(&dump_file, "mDreamingLockscreen=false\n").expect("write dumpsys");

    let fake_emu = tool_dir.join("emulator");
    let emu_script = format!(
        "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_Mirror\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\ntouch \"{}\"\nexit 0\n",
        emu_log.display(),
        booted_marker.display()
    );
    write_executable(&fake_emu, &emu_script);

    let fake_adb = tool_dir.join("adb");
    let adb_script = format!(
        "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"devices\" ]; then\n  if [ -f \"{}\" ]; then\n    printf 'List of devices attached\\nemulator-5554 device model:Pixel_Mirror\\n'\n  else\n    printf 'List of devices attached\\n'\n  fi\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  if [ -f \"{}\" ]; then\n    printf 'Pixel_Mirror\\nOK\\n'\n    exit 0\n  fi\n  exit 1\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  if [ -f \"{}\" ]; then\n    printf '1\\n'\n  else\n    printf '0\\n'\n  fi\n  exit 0\nfi\nif [ \"$3\" = \"exec-out\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$4\" = \"dumpsys\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
        adb_log.display(),
        booted_marker.display(),
        booted_marker.display(),
        booted_marker.display(),
        frame_file.display(),
        dump_file.display()
    );
    write_executable(&fake_adb, &adb_script);

    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("adb", Some(fake_adb));
    bridges.set_test_tool_path("emulator", Some(fake_emu));

    let (unknown_status, unknown_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Unknown_AVD",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(unknown_status, StatusCode::NOT_FOUND, "{unknown_body}");
    assert!(!emu_log.exists());

    let (status, created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_Mirror",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let surface_id = created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (ticket_status, ticket_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/live-surfaces/{surface_id}/ticket"),
        Some(&owner_auth),
        None,
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(ticket_status, StatusCode::OK, "{ticket_body}");
    let ticket = ticket_body["ticket"].as_str().expect("ticket");
    let mut ws = ws_connect(
        h.server.port(),
        &format!("/ws/live-surface?surfaceId={surface_id}&ticket={ticket}"),
        None,
        None,
        None,
    )
    .await
    .expect("ws connect");
    let ready = recv_next_message_of_type(&mut ws, "ready").await;

    let frame = recv_next_binary_frame(&mut ws).await;
    let (header, payload) = decode_live_surface_frame(&frame).expect("decode frame");
    assert_eq!(header.codec, LiveSurfaceFrameCodec::Png);
    assert_eq!((header.width, header.height), (1080, 2400));
    assert!(payload.starts_with(b"\x89PNG\r\n\x1a\n"));

    let emu_args = fs::read_to_string(&emu_log).expect("emu log");
    assert!(
        emu_args.contains("-avd Pixel_Mirror -no-window -no-audio -no-boot-anim"),
        "expected windowless emulator launch, got: {emu_args}"
    );
    assert_eq!(emu_args.lines().count(), 1);

    let (dup_avd_status, dup_avd_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_Mirror",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(dup_avd_status, StatusCode::CONFLICT, "{dup_avd_body}");

    let (dup_serial_status, dup_serial_body) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5554",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(dup_serial_status, StatusCode::CONFLICT, "{dup_serial_body}");

    ws.send(Message::Text(
        json!({
            "type": "control.claim",
            "requestId": "claim-avd",
            "expectedEpoch": ready["controlEpoch"]
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("claim control");
    let claimed = recv_next_message_of_type(&mut ws, "control.changed").await;
    let epoch = claimed["controlEpoch"].as_u64().expect("epoch");

    ws.send(Message::Text(
        json!({
            "type": "input",
            "controlEpoch": epoch,
            "inputId": "tap-avd",
            "isComposing": false,
            "action": { "kind": "tap", "point": { "x": 0.5, "y": 0.5 } }
        })
        .to_string()
        .into(),
    ))
    .await
    .expect("send tap");
    let ack = recv_next_message_of_type(&mut ws, "input.ack").await;
    assert_eq!(ack["accepted"].as_bool(), Some(true), "{ack}");

    let adb_text = fs::read_to_string(&adb_log).expect("adb log");
    assert!(
        adb_text.contains("-s emulator-5554 shell input tap 540 1200"),
        "expected tap on resolved emulator serial, got:\n{adb_text}"
    );
    assert!(!adb_text.contains("-s avd:Pixel_Mirror"));

    let _ = ws.close(None).await;
    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surface_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let adb_after_close = fs::read_to_string(&adb_log).expect("adb log after close");
    assert!(!adb_after_close.contains("emu kill"));

    let (ts_port, ts_stop) = h.spawn_tailscale_ingress("phone.tailnet.ts.net").await;
    let (ro_token, _) = h.issue_mobile_token(
        "ro-shutdown-check",
        "mobile:readonly",
        "phone.tailnet.ts.net",
        vec![h.allowed_project_id.clone()],
    );
    let (ro_shutdown_status, ro_shutdown_body) = http_json(
        ts_port,
        Method::POST,
        "/api/qa/mobile/devices/android/emulator-5554/shutdown",
        Some(&format!("Bearer {ro_token}")),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(
        ro_shutdown_status,
        StatusCode::FORBIDDEN,
        "{ro_shutdown_body}"
    );
    let _ = ts_stop.send(true);
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn second_avd_request_during_boot_cannot_steal_existing_owner_claim_e2e() {
    let h = TestHarness::start("bridge-android-boot-race").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-android-boot-race-bin");
    let adb_devices = tool_dir.join("adb_devices.txt");
    let adb_boot = tool_dir.join("adb_boot.txt");
    let emu_log = tool_dir.join("emu.log");
    let fake_emu = tool_dir.join("emulator");
    let fake_adb = tool_dir.join("adb");

    fs::write(&adb_devices, "List of devices attached\n").expect("devices");
    fs::write(&adb_boot, "0\n").expect("boot");
    write_executable(
        &fake_emu,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_BootRace\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            emu_log.display()
        ),
    );
    write_executable(
        &fake_adb,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  printf 'Pixel_BootRace\\nOK\\n'\n  exit 0\nfi\nif [ \"$3\" = \"shell\" ] && [ \"$4\" = \"getprop\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
            adb_devices.display(),
            adb_boot.display()
        ),
    );

    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("adb", Some(fake_adb));
    bridges.set_test_tool_path("emulator", Some(fake_emu));

    let (status_a, created_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_BootRace",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status_a, StatusCode::CREATED, "{created_a}");
    let surf_a_id = created_a["surfaceId"]
        .as_str()
        .expect("surf A id")
        .to_string();

    fs::write(
        &adb_devices,
        "List of devices attached\nemulator-5558 device model:Pixel_BootRace\n",
    )
    .expect("update devices");

    let (status_b, body_b) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_BootRace",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status_b, StatusCode::CONFLICT, "{body_b}");

    let (get_a_status, _) = http_json(
        h.server.port(),
        Method::GET,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(get_a_status, StatusCode::OK);

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn unknown_avd_name_fails_closed_and_scoped_mobile_cannot_boot_or_shutdown_shared_host_devices()
 {
    let h = TestHarness::start("bridge-android-scope-failclosed").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("bridge-android-scope-bin");
    let fake_emu = tool_dir.join("emulator");
    let fake_adb = tool_dir.join("adb");
    let emu_log = tool_dir.join("emu.log");

    write_executable(
        &fake_emu,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_FailClosed\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            emu_log.display()
        ),
    );
    write_executable(
        &fake_adb,
        "#!/bin/sh\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  exit 1\nfi\nexit 0\n",
    );

    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("adb", Some(fake_adb));
    bridges.set_test_tool_path("emulator", Some(fake_emu));

    let (status_a, created_a) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_FailClosed",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status_a, StatusCode::CREATED, "{created_a}");
    let surf_a_id = created_a["surfaceId"]
        .as_str()
        .expect("surf A id")
        .to_string();

    let (status_b, body_b) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.foreign_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5566",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(status_b, StatusCode::CONFLICT, "{body_b}");

    let (ts_port, ts_stop) = h.spawn_tailscale_ingress("phone.tailnet.ts.net").await;
    let (scoped_token, _) = h.issue_mobile_token(
        "scoped-std-device-gate",
        "mobile:standard",
        "phone.tailnet.ts.net",
        vec![h.allowed_project_id.clone()],
    );

    let (scoped_boot_status, scoped_boot_body) = http_json(
        ts_port,
        Method::POST,
        "/api/qa/mobile/devices/android/avd:Pixel_FailClosed/boot",
        Some(&format!("Bearer {scoped_token}")),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({ "windowless": true })),
    )
    .await;
    assert_eq!(
        scoped_boot_status,
        StatusCode::FORBIDDEN,
        "{scoped_boot_body}"
    );

    let (scoped_shutdown_status, scoped_shutdown_body) = http_json(
        ts_port,
        Method::POST,
        "/api/qa/mobile/devices/android/emulator-5566/shutdown",
        Some(&format!("Bearer {scoped_token}")),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(
        scoped_shutdown_status,
        StatusCode::FORBIDDEN,
        "{scoped_shutdown_body}"
    );

    let (del_status, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{surf_a_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(del_status, StatusCode::OK);
    let _ = ts_stop.send(true);
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}

#[tokio::test]
async fn option1_project_scoped_mobile_lifecycle_policy_enforced_across_all_routes_e2e() {
    let fixture: Value =
        serde_json::from_str(ACCESS_AND_CAPS_FIXTURE).expect("access fixture json");
    let expected_forbidden = &fixture["projectScopedDeviceLifecycleForbiddenResponse"];
    let expected_status =
        StatusCode::from_u16(expected_forbidden["status"].as_u64().expect("status") as u16)
            .expect("status code");
    let expected_body = &expected_forbidden["body"];

    let h = TestHarness::start("option1-scoped-lifecycle").await;
    let owner_auth = format!("Bearer {TOKEN}");
    let tool_dir = temp_dir("option1-scoped-lifecycle-bin");
    let fake_emu = tool_dir.join("emulator");
    let fake_adb = tool_dir.join("adb");
    let emu_log = tool_dir.join("emu.log");
    let adb_log = tool_dir.join("adb.log");
    let frame_file = tool_dir.join("frame.bin");
    let dump_file = tool_dir.join("dumpsys.txt");
    fs::write(&frame_file, minimal_png(1080, 2400)).expect("write frame");
    fs::write(&dump_file, "mDreamingLockscreen=false\n").expect("write dumpsys");

    write_executable(
        &fake_emu,
        &format!(
            "#!/bin/sh\nif [ \"$1\" = \"-list-avds\" ]; then\n  printf 'Pixel_Policy\\n'\n  exit 0\nfi\nprintf '%s\\n' \"$*\" >> \"{}\"\nexit 0\n",
            emu_log.display()
        ),
    );
    write_executable(
        &fake_adb,
        &format!(
            "#!/bin/sh\nprintf '%s\\n' \"$*\" >> \"{}\"\nif [ \"$1\" = \"devices\" ]; then\n  printf 'List of devices attached\\nemulator-5570 device model:Existing_Phone\\n'\n  exit 0\nfi\nif [ \"$3\" = \"emu\" ] && [ \"$4\" = \"avd\" ] && [ \"$5\" = \"name\" ]; then\n  printf 'Existing_Phone\\nOK\\n'\n  exit 0\nfi\nif [ \"$3\" = \"exec-out\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nif [ \"$4\" = \"dumpsys\" ]; then\n  cat \"{}\"\n  exit 0\nfi\nexit 0\n",
            adb_log.display(),
            frame_file.display(),
            dump_file.display()
        ),
    );

    let bridges = &h.server.state().batch3_state.live_surface_bridges;
    bridges.set_test_tool_path("adb", Some(fake_adb));
    bridges.set_test_tool_path("emulator", Some(fake_emu));

    let (ts_port, ts_stop) = h.spawn_tailscale_ingress("phone.tailnet.ts.net").await;
    let (scoped_token, _) = h.issue_mobile_token(
        "scoped-opt1",
        "mobile:standard",
        "phone.tailnet.ts.net",
        vec![h.allowed_project_id.clone()],
    );
    let scoped_auth = format!("Bearer {scoped_token}");

    let (qa_boot_st, qa_boot_body) = http_json(
        ts_port,
        Method::POST,
        "/api/qa/mobile/devices/android/avd:Pixel_Policy/boot",
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({ "windowless": true })),
    )
    .await;
    assert_eq!(qa_boot_st, expected_status, "{qa_boot_body}");
    assert_eq!(&qa_boot_body, expected_body);

    let (qa_shut_st, qa_shut_body) = http_json(
        ts_port,
        Method::POST,
        "/api/qa/mobile/devices/android/emulator-5570/shutdown",
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({})),
    )
    .await;
    assert_eq!(qa_shut_st, expected_status, "{qa_shut_body}");
    assert_eq!(&qa_shut_body, expected_body);

    let (mirror_avd_st, mirror_avd_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_Policy",
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(mirror_avd_st, expected_status, "{mirror_avd_body}");
    assert_eq!(&mirror_avd_body, expected_body);
    assert!(!emu_log.exists());
    assert!(!adb_log.exists());

    let (mirror_ios_booted_st, mirror_ios_booted_body) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({
            "kind": "ios",
            "targetId": "booted",
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(
        mirror_ios_booted_st,
        StatusCode::FORBIDDEN,
        "{mirror_ios_booted_body}"
    );

    let (allow_st, allow_created) = http_json(
        ts_port,
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        Some(json!({
            "kind": "android",
            "targetId": "emulator-5570",
            "viewerMode": "mobile_single",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(allow_st, StatusCode::CREATED, "{allow_created}");
    let allow_surface_id = allow_created["surfaceId"]
        .as_str()
        .expect("surfaceId")
        .to_string();

    let (del_st, _) = http_json(
        ts_port,
        Method::DELETE,
        &format!("/api/live-surfaces/{allow_surface_id}"),
        Some(&scoped_auth),
        Some("phone.tailnet.ts.net"),
        None,
        None,
    )
    .await;
    assert_eq!(del_st, StatusCode::OK);
    assert!(
        !fs::read_to_string(&adb_log)
            .unwrap_or_default()
            .contains("emu kill")
    );

    let (owner_avd_st, owner_avd_created) = http_json(
        h.server.port(),
        Method::POST,
        &format!("/api/sessions/{}/live-surfaces", h.allowed_session_id),
        Some(&owner_auth),
        None,
        None,
        Some(json!({
            "kind": "android",
            "targetId": "avd:Pixel_Policy",
            "viewerMode": "docked",
            "maxFps": 10
        })),
    )
    .await;
    assert_eq!(owner_avd_st, StatusCode::CREATED, "{owner_avd_created}");
    let owner_surf_id = owner_avd_created["surfaceId"]
        .as_str()
        .expect("owner surf id")
        .to_string();
    let (owner_del_st, _) = http_json(
        h.server.port(),
        Method::DELETE,
        &format!("/api/live-surfaces/{owner_surf_id}"),
        Some(&owner_auth),
        None,
        None,
        None,
    )
    .await;
    assert_eq!(owner_del_st, StatusCode::OK);

    let _ = ts_stop.send(true);
    let _ = fs::remove_dir_all(&tool_dir);
    h.shutdown().await;
}
