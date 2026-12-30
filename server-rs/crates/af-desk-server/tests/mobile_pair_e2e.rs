#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::routes_batch2::pair_verification_code;
use af_desk_server::server::{RunningServer, spawn_server_isolated};
use af_journey_runner::sandbox::{
    OutOfProcessSandbox, RunnerPaths, SANDBOX_TOKEN, SandboxLaunchConfig,
};
use futures_util::{SinkExt, StreamExt};
use http::header::{AUTHORIZATION, CONTENT_TYPE, HOST};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use url::Url;

#[path = "common/fake_provider.rs"]
pub mod fake_provider;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-mobile-pair-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-pair".to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-pair-e2e".to_string(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
    }
}

async fn send_http(
    port: u16,
    method: &str,
    path: &str,
    host_header: Option<&str>,
    bearer: Option<&str>,
    json_body: Option<&Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = match json_body {
        Some(v) => bytes::Bytes::from(serde_json::to_vec(v).expect("encode")),
        None => bytes::Bytes::new(),
    };
    let host_val = host_header
        .map(ToString::to_string)
        .unwrap_or_else(|| format!("127.0.0.1:{port}"));
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header(HOST, host_val);
    if let Some(tok) = bearer {
        builder = builder.header(AUTHORIZATION, format!("Bearer {tok}"));
    }
    if json_body.is_some() {
        builder = builder.header(CONTENT_TYPE, "application/json");
    }
    let req = builder.body(Full::new(bytes)).expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn connect_ws(url: &str, bearer: Option<&str>) -> Result<Socket, StatusCode> {
    let mut req = url.into_client_request().expect("ws client request");
    if let Some(tok) = bearer {
        req.headers_mut().insert(
            AUTHORIZATION,
            format!("Bearer {tok}").parse().expect("auth header"),
        );
    }
    match tokio_tungstenite::connect_async(req).await {
        Ok((ws, _)) => Ok(ws),
        Err(tokio_tungstenite::tungstenite::Error::Http(resp)) => Err(resp.status()),
        Err(err) => panic!("unexpected ws error: {err}"),
    }
}

async fn read_frame(ws: &mut Socket) -> Value {
    let frame = tokio::time::timeout(Duration::from_secs(5), ws.next())
        .await
        .expect("missing frame")
        .expect("socket closed")
        .expect("websocket frame");
    serde_json::from_slice(&frame.into_data()).expect("json frame")
}

async fn assert_revoked(ws: &mut Socket) {
    use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;

    let next = tokio::time::timeout(Duration::from_secs(2), ws.next())
        .await
        .expect("revoked socket still open");
    match next {
        Some(Ok(Message::Close(Some(frame)))) => {
            assert_eq!(
                frame.code,
                CloseCode::Library(4001),
                "unexpected close code: {frame:?}"
            );
            assert_eq!(frame.reason.as_str(), "session_revoked");
        }
        Some(Ok(Message::Close(frame))) => {
            panic!("revoked socket closed without 4001 frame: {frame:?}");
        }
        Some(Ok(_)) => panic!("revoked socket received data"),
        Some(Err(err)) => panic!("unexpected websocket error: {err}"),
        None => panic!("revoked socket closed without 4001 frame"),
    }
}

async fn expect_pong(ws: &mut Socket) {
    ws.send(Message::text(r#"{"type":"ping","id":"probe"}"#))
        .await
        .expect("send ping");
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let frame = read_frame(ws).await;
            if frame["type"] == "pong" {
                assert_eq!(frame["id"], "probe");
                return;
            }
        }
    })
    .await
    .expect("missing pong");
}

async fn ticket_url(srv: &OutOfProcessSandbox, token: &str) -> String {
    let (status, response) = srv
        .request_with_token(Method::POST, "/api/auth/ws-ticket", token, None)
        .await
        .expect("request ticket");
    assert_eq!(status, StatusCode::OK);
    let ticket = response["ticket"].as_str().expect("ws ticket");
    format!("ws://127.0.0.1:{}/ws?ticket={ticket}", srv.port)
}

async fn expect_turn(ws: &mut Socket, sid: &str) -> [i64; 2] {
    tokio::time::timeout(Duration::from_secs(10), async {
        let mut seq = [0, 0];
        loop {
            let frame = read_frame(ws).await;
            for event in frame["events"].as_array().into_iter().flatten() {
                if event["type"] != "agent.item.completed" || event["payload"]["sessionId"] != sid {
                    continue;
                }
                let item = &event["payload"]["item"];
                let n = event["seq"].as_i64().expect("item sequence");
                if item["kind"] == "user_message" && item["input"]["text"] == "after revoke" {
                    seq[0] = n;
                }
                if item["kind"] == "assistant_message" && item["text"] == "conformance ok" {
                    seq[1] = n;
                    assert!(seq[0] > 0 && seq[0] < seq[1]);
                    return seq;
                }
            }
        }
    })
    .await
    .expect("missing user or assistant item")
}

async fn revoke_subscriptions(provider: SupportedProvider) {
    let srv = OutOfProcessSandbox::start(SandboxLaunchConfig {
        label: format!("revoke-{}", provider.id()),
        paths: RunnerPaths {
            server_bin: env!("CARGO_BIN_EXE_af-desk-server").into(),
            migrations_dir: migrations_dir(),
            ..Default::default()
        },
        ..Default::default()
    })
    .await
    .expect("isolated server");
    fake_provider::build_universal_fake_cli(
        &srv.path("bin").join(provider.descriptor().binary_name),
        &fake_provider::FakeCliSpec::default(),
    );
    let old = srv
        .provision_mobile_token("mobile:standard")
        .await
        .expect("pair device");
    let other = srv
        .provision_mobile_token("mobile:readonly")
        .await
        .expect("pair observer");
    let url = format!("ws://127.0.0.1:{}/ws", srv.port);
    let mut direct = connect_ws(&url, Some(&old)).await.expect("direct");
    let mut ticket = connect_ws(&ticket_url(&srv, &old).await, None)
        .await
        .expect("ticket");
    let unused = ticket_url(&srv, &old).await;
    let mut observer = connect_ws(&url, Some(&other)).await.expect("observer");
    let mut owner = connect_ws(&url, Some(SANDBOX_TOKEN)).await.expect("owner");
    for socket in [&mut direct, &mut ticket, &mut observer, &mut owner] {
        assert_eq!(read_frame(socket).await["type"], "hello");
        expect_pong(socket).await;
    }

    let (status, revoked) = srv
        .request_with_token(Method::DELETE, "/api/mobile/devices/current", &old, None)
        .await
        .expect("revoke");
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked["revoked"], true);
    let (status, session) = srv
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider.id(), "cwd": srv.path("repos/main"), "text": "after revoke"
            })),
        )
        .await
        .expect("owner send");
    assert_eq!(status, StatusCode::CREATED);
    let sid = session["sessionId"].as_str().expect("session");
    let seq = expect_turn(&mut owner, sid).await;
    assert_eq!(expect_turn(&mut observer, sid).await, seq);

    let replay = Message::text(json!({"type":"subscribe","fromSeq":0}).to_string());
    assert_revoked(&mut direct).await;
    let _ = ticket.send(replay.clone()).await;
    assert_revoked(&mut ticket).await;
    for (token, expected) in [
        (&old, StatusCode::UNAUTHORIZED),
        (&other, StatusCode::FORBIDDEN),
    ] {
        let (status, _) = srv
            .request_with_token(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                token,
                Some(json!({"text":"denied"})),
            )
            .await
            .expect("denied write");
        assert_eq!(status, expected);
    }
    let snap = srv.wait_for_session_terminal(sid).await.expect("snapshot");
    assert_eq!(snap["turns"].as_array().expect("turns").len(), 1);
    assert_eq!(snap["items"].as_array().expect("items").len(), 2);
    assert_eq!(snap["items"][0]["item"]["input"]["text"], "after revoke");
    assert_eq!(snap["items"][1]["item"]["text"], "conformance ok");
    let fresh = srv
        .provision_mobile_token("mobile:standard")
        .await
        .expect("pair again");
    let mut restored = connect_ws(&url, Some(&fresh)).await.expect("new session");
    assert_eq!(read_frame(&mut restored).await["type"], "hello");
    restored.send(replay).await.expect("replay");
    assert_eq!(expect_turn(&mut restored, sid).await, seq);
    assert_eq!(
        connect_ws(&url, Some(&old)).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        connect_ws(&unused, None).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    expect_pong(&mut observer).await;
    expect_pong(&mut restored).await;
    let (status, _) = srv
        .request(Method::DELETE, "/api/network/devices", None)
        .await
        .expect("revoke all");
    assert_eq!(status, StatusCode::OK);
    assert_revoked(&mut observer).await;
    assert_revoked(&mut restored).await;
    expect_pong(&mut owner).await;
    srv.shutdown().await;
}

#[tokio::test]
async fn revoked_subscriptions_stop_live_and_replay() {
    for provider in SupportedProvider::ALL {
        revoke_subscriptions(provider).await;
    }
}

fn assert_fail_closed_without_serve(status: StatusCode, body: &Value) {
    let code = body["error"]["code"].as_str().unwrap_or_default();
    assert!(
        matches!(
            (status, code),
            (StatusCode::CONFLICT, "tailscale_not_enabled")
                | (StatusCode::SERVICE_UNAVAILABLE, "tailscale_unavailable")
        ),
        "expected fail-closed pairing without Tailscale Serve, got {status} {body}"
    );
    assert!(body.get("pairUri").is_none());
    assert!(body.get("code").is_none());
}

async fn shutdown_server(srv: RunningServer) {
    srv.shutdown().await;
}

async fn spawn_isolated_pair_server(root: &Path, cfg: Config) -> RunningServer {
    let home = root.join("home");
    let bin = root.join("bin");
    fs::create_dir_all(&home).expect("mkdir home");
    fs::create_dir_all(&bin).expect("mkdir bin");
    spawn_server_isolated(cfg, home, bin)
        .await
        .expect("spawn isolated server")
}

#[tokio::test]
async fn mobile_pair_e2e_flow_and_revocation() {
    let root = temp_dir("flow");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv: RunningServer =
        spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();

    let (st, env_json) = send_http(
        port,
        "GET",
        "/.well-known/afdesk/environment",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let env_id = env_json["environmentId"]
        .as_str()
        .expect("environmentId")
        .to_string();
    assert!(!env_id.is_empty());
    assert_eq!(
        env_json["serverVersion"].as_str(),
        Some(env!("CARGO_PKG_VERSION"))
    );
    assert!(env_json.get("afVersion").is_some());

    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "version": "0.9.4-test" } }).to_string(),
    )
    .expect("write tools.lock.json");
    let (st, env_with_af) = send_http(
        port,
        "GET",
        "/.well-known/afdesk/environment",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(env_with_af["environmentId"].as_str(), Some(env_id.as_str()));
    assert_eq!(env_with_af["afVersion"].as_str(), Some("0.9.4-test"));

    let (st, unauth_pair) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        None,
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(unauth_pair["error"]["code"], "unauthorized");

    let (st, closed_get) = send_http(
        port,
        "GET",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_fail_closed_without_serve(st, &closed_get);

    let (st, closed_post) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": false })),
    )
    .await;
    assert_fail_closed_without_serve(st, &closed_post);

    let (st, closed_ts_pair) = send_http(
        port,
        "POST",
        "/api/network/tailscale/pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_fail_closed_without_serve(st, &closed_ts_pair);

    let (st, pair_get) = send_http(
        port,
        "GET",
        "/api/network/mobile-pair?allowLoopback=true",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let get_code = pair_get["code"].as_str().expect("get pair code");
    assert!(get_code.starts_with("afp_"));
    assert_eq!(pair_get["loopbackOnly"], true);

    let (st, pair_post) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pair_post["loopbackOnly"], true);
    assert_eq!(pair_post["scope"], "mobile:standard");
    assert_eq!(pair_post["host"], format!("127.0.0.1:{port}"));
    let expected_base = format!("http://127.0.0.1:{port}");
    assert_eq!(pair_post["recommendedBaseUrl"], expected_base);
    assert_eq!(pair_post["environmentId"], env_id);
    let code = pair_post["code"].as_str().expect("code").to_string();
    assert!(code.starts_with("afp_"));
    assert!(pair_post["expiresAt"].as_str().is_some());
    assert_eq!(
        pair_post["candidates"],
        json!([{ "kind": "local", "baseUrl": expected_base }])
    );

    let pair_uri_str = pair_post["pairUri"].as_str().expect("pairUri");
    let parsed_uri = Url::parse(pair_uri_str).expect("parse pairUri");
    assert_eq!(parsed_uri.scheme(), "agentflow");
    assert_eq!(parsed_uri.host_str(), Some("pair"));
    let query_map: HashMap<String, String> = parsed_uri.query_pairs().into_owned().collect();
    assert_eq!(
        query_map.get("host").map(String::as_str),
        Some(expected_base.as_str())
    );
    assert_eq!(
        query_map.get("code").map(String::as_str),
        Some(code.as_str())
    );
    assert_eq!(
        query_map.get("env").map(String::as_str),
        Some(env_id.as_str())
    );
    assert_eq!(query_map.get("version").map(String::as_str), Some("0.1.0"));
    assert_eq!(
        query_map.get("scope").map(String::as_str),
        Some("mobile:standard")
    );
    let uri_expires_ms: i64 = query_map
        .get("expiresAt")
        .expect("pairUri expiresAt")
        .parse()
        .expect("expiresAt epoch ms");
    let body_expires_ms =
        chrono::DateTime::parse_from_rfc3339(pair_post["expiresAt"].as_str().expect("expiresAt"))
            .expect("rfc3339 expiresAt")
            .timestamp_millis();
    assert_eq!(uri_expires_ms, body_expires_ms);
    let query_keys: Vec<String> = parsed_uri
        .query_pairs()
        .map(|(k, _)| k.into_owned())
        .collect();
    assert_eq!(
        query_keys,
        ["host", "code", "env", "version", "scope", "expiresAt"]
    );
    let verification_code = pair_post["verificationCode"]
        .as_str()
        .expect("verificationCode")
        .to_string();
    assert_eq!(pair_post["verificationVersion"], 1);
    assert_eq!(
        verification_code,
        pair_verification_code(&code, &expected_base, &env_id, "mobile:standard")
    );
    assert_eq!(verification_code.chars().count(), 9);

    let (st, sas_only_exchange) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": verification_code,
            "deviceName": "Short Code Phone",
            "env": env_id,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(sas_only_exchange["error"]["code"], "invalid_pair_code");

    let compact_sas: String = verification_code
        .chars()
        .filter(char::is_ascii_hexdigit)
        .collect();
    let (st, compact_sas_exchange) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({ "code": compact_sas, "deviceName": "Short Code Phone" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(compact_sas_exchange["error"]["code"], "invalid_pair_code");

    let (st, bad_env_exchange) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": get_code,
            "deviceName": "Wrong Env Phone",
            "env": "wrong-env",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(bad_env_exchange["error"]["code"], "invalid_pair_code");

    let (st, exchange) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code,
            "deviceName": "Pixel 9 Test",
            "platform": "android",
            "env": env_id,
            "host": format!("127.0.0.1:{port}"),
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let session_id = exchange["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let session_token = exchange["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string();
    assert!(!session_id.is_empty());
    assert!(session_token.starts_with("cds_"));
    assert_eq!(exchange["scope"], "mobile:standard");
    assert_eq!(exchange["boundHost"], format!("127.0.0.1:{port}"));
    assert!(exchange["expiresAt"].as_str().is_some());
    assert_eq!(exchange["hostId"], env_id);
    assert_eq!(exchange["serverVersion"], env!("CARGO_PKG_VERSION"));

    let persisted_raw =
        fs::read_to_string(data_dir.join("remote-access.json")).expect("read remote-access.json");
    assert!(!persisted_raw.contains(&session_token));
    assert!(!persisted_raw.contains(&code));
    assert!(persisted_raw.contains("tokenHash"));
    assert!(persisted_raw.contains(&session_id));

    let (st, replay) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code,
            "deviceName": "Replay Phone",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(replay["error"]["code"], "invalid_pair_code");

    let (st, missing_code) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({ "deviceName": "No Code" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(missing_code["error"]["code"], "invalid_pair_code");

    let (st, snap) = send_http(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&session_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(snap.get("seq").is_some());

    let (st, emu_snap) = send_http(
        port,
        "GET",
        "/api/snapshot",
        Some(&format!("10.0.2.2:{port}")),
        Some(&session_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(emu_snap.get("seq").is_some());

    let (st, devices_resp) = send_http(
        port,
        "GET",
        "/api/mobile/devices",
        None,
        Some(&session_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let devices_str = devices_resp.to_string();
    assert!(!devices_str.contains("tokenHash"));
    assert!(devices_str.contains(&session_id));

    let (st, unverified_snap) = send_http(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some("cds_unverified"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(unverified_snap["error"]["code"], "unauthorized");

    let (st, unverified_ticket) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some("cds_unverified"),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(unverified_ticket["error"]["code"], "unauthorized");

    let ws_unverified_status =
        connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some("cds_unverified"))
            .await
            .expect_err("cds_unverified must fail ws upgrade");
    assert_eq!(ws_unverified_status, StatusCode::UNAUTHORIZED);

    let (older, newer) = {
        let state = srv.state();
        let db = state.db.as_ref().expect("database");
        let seed = |name: &str| {
            let (s, _) = db
                .create_session(
                    &json!({"provider":"claude", "cwd":root}),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .unwrap();
            db.append_session_turn_message(
                &s.id,
                "messages",
                &json!({"text":format!("project-notes {name}")}),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .unwrap();
            s.id
        };
        (seed("old"), seed("new"))
    };
    let first = "/api/search/transcripts?q=project-notes&includeArchived=false&limit=1";
    let (st, page) = send_http(port, "GET", first, None, Some(&session_token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(page["hits"][0]["sessionId"], newer);
    let next = format!("{first}&cursor={}", page["nextCursor"].as_str().unwrap());
    let search = next.as_str();
    let (st, page) = send_http(port, "GET", search, None, Some(&session_token), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(page["hits"][0]["sessionId"], older);

    let (st, ticket_resp) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&session_token),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ws_ticket = ticket_resp["ticket"].as_str().expect("ws ticket");

    let mut ws = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws?ticket={ws_ticket}"),
        None,
    )
    .await
    .expect("ws ticket connect");
    let hello_msg = ws.next().await.expect("hello frame").expect("hello ok");
    let hello_json: Value =
        serde_json::from_str(hello_msg.to_text().expect("hello text")).expect("hello json");
    assert_eq!(hello_json["type"], "hello");
    ws.send(Message::Text(
        json!({ "type": "ping", "id": "pair-ws-1" })
            .to_string()
            .into(),
    ))
    .await
    .expect("send ping");
    let pong_msg = ws.next().await.expect("pong frame").expect("pong ok");
    let pong_json: Value =
        serde_json::from_str(pong_msg.to_text().expect("pong text")).expect("pong json");
    assert_eq!(pong_json["type"], "pong");
    assert_eq!(pong_json["id"], "pair-ws-1");

    let mut ws_direct = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(&session_token))
        .await
        .expect("direct cds_ ws connect");
    let direct_hello = ws_direct
        .next()
        .await
        .expect("direct hello")
        .expect("direct ok");
    let direct_json: Value =
        serde_json::from_str(direct_hello.to_text().expect("text")).expect("json");
    assert_eq!(direct_json["type"], "hello");

    let (st, del_resp) = send_http(
        port,
        "DELETE",
        &format!("/api/network/devices/{session_id}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(del_resp["ok"], true);
    assert_eq!(del_resp["revoked"], true);
    let (st, post_revoke_bot) = send_http(
        port,
        "POST",
        "/api/bots",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "botId": "bot-post-revoke-flow",
            "slug": "bot-post-revoke-flow",
            "displayName": "Post Revoke Flow Probe",
            "kind": "specialist",
            "role": "upstream_radar",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "post revoke bot: {post_revoke_bot}"
    );
    assert_revoked(&mut ws).await;
    assert_revoked(&mut ws_direct).await;

    let (st, denied) = send_http(port, "GET", search, None, Some(&session_token), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(denied["error"]["code"], "unauthorized");
    let (st, _) = send_http(port, "GET", search, None, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);

    let (st, post_revoke_snap) = send_http(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&session_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(post_revoke_snap["error"]["code"], "unauthorized");

    let (st, post_revoke_ticket) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&session_token),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(post_revoke_ticket["error"]["code"], "unauthorized");

    let post_revoke_ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(&session_token))
        .await
        .expect_err("revoked cds_ must fail ws upgrade");
    assert_eq!(post_revoke_ws, StatusCode::UNAUTHORIZED);

    let (st, pair_2) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_2 = pair_2["code"].as_str().expect("code_2").to_string();

    let (st, pair_3) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_3 = pair_3["code"].as_str().expect("code_3").to_string();
    let (st, scope_escalate) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_3,
            "deviceName": "Escalator",
            "scope": "mobile:standard",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(scope_escalate["error"]["code"], "mobile_scope_denied");

    let (st, ex_2) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({ "code": code_2, "deviceName": "iPhone RO" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(ex_2["scope"], "mobile:readonly");
    let session_id_2 = ex_2["sessionId"]
        .as_str()
        .expect("session_id_2")
        .to_string();
    let token_2 = ex_2["sessionToken"].as_str().expect("token_2").to_string();

    let (st, ro_snap) = send_http(port, "GET", "/api/snapshot", None, Some(&token_2), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(ro_snap.get("seq").is_some());
    let (st, retry) = send_http(port, "GET", search, None, Some(&token_2), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(retry, page);
    srv.state()
        .db
        .as_ref()
        .unwrap()
        .set_session_archived(&older, true)
        .expect("archive older session");

    let (st, ro_ticket) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&token_2),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(ro_ticket["ticket"].as_str().is_some());

    let (st, ro_post_denied) = send_http(
        port,
        "POST",
        "/api/sessions",
        None,
        Some(&token_2),
        Some(&json!({ "role": "worker" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(ro_post_denied["error"]["code"], "forbidden");

    let (st, qa_node_denied) = send_http(
        port,
        "POST",
        "/api/qa-node/jobs/req-1/android/1/report",
        None,
        Some(&token_2),
        Some(&json!({ "verdict": "PASS" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(qa_node_denied["error"]["code"], "forbidden");

    let (st, net_cds_denied) =
        send_http(port, "GET", "/api/network", None, Some(&token_2), None).await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(net_cds_denied["error"]["code"], "forbidden");

    let (st, bad_put_net) = send_http(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "devices": [], "passwordHash": "deadbeef" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_put_net["error"]["code"], "invalid_network_field");

    let (st, get_net) = send_http(port, "GET", "/api/network", None, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(get_net.get("passwordHash").is_none());

    let (st, bad_did_1) = send_http(
        port,
        "DELETE",
        "/api/network/devices/bad.id",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_did_1["error"]["code"], "invalid_device_id");

    let (st, bad_did_2) = send_http(
        port,
        "DELETE",
        "/api/mobile/devices/bad%20id",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_did_2["error"]["code"], "invalid_device_id");

    let (st, pair_keep) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let code_keep = pair_keep["code"].as_str().expect("code_keep").to_string();

    let (st, bad_host_ex) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_keep,
            "deviceName": "Mismatch",
            "host": "evil.example:9999"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(bad_host_ex["error"]["code"], "invalid_pair_code");

    let (st, good_after_mismatch) = send_http(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        None,
        Some(&json!({
            "code": code_keep,
            "deviceName": "Matched After Retry"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let matched_id = good_after_mismatch["sessionId"]
        .as_str()
        .expect("matched_id")
        .to_string();
    let matched_token = good_after_mismatch["sessionToken"]
        .as_str()
        .expect("matched_token")
        .to_string();
    assert_ne!(matched_id, session_id_2);

    let (st, revoke_matched) = send_http(
        port,
        "DELETE",
        &format!("/api/network/devices/{matched_id}"),
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(revoke_matched["ok"], true);
    assert_eq!(revoke_matched["revoked"], true);

    let (st, put_after_revoke) = send_http(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let put_ids: Vec<&str> = put_after_revoke["devices"]
        .as_array()
        .expect("put_after_revoke devices")
        .iter()
        .filter_map(|d| d["id"].as_str())
        .collect();
    assert!(!put_ids.contains(&matched_id.as_str()));
    assert!(put_ids.contains(&session_id_2.as_str()));

    for list_path in ["/api/network", "/api/mobile/devices"] {
        let (st, listed) = send_http(port, "GET", list_path, None, Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        let ids: Vec<&str> = listed["devices"]
            .as_array()
            .expect("devices array")
            .iter()
            .filter_map(|d| d["id"].as_str())
            .collect();
        assert!(!ids.contains(&matched_id.as_str()));
        assert!(ids.contains(&session_id_2.as_str()));
    }

    let (st, revoked_snap) = send_http(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&matched_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(revoked_snap["error"]["code"], "unauthorized");
    let (st, kept_snap) = send_http(port, "GET", "/api/snapshot", None, Some(&token_2), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(kept_snap.get("seq").is_some());

    let (st, wrong_port_host) = send_http(
        port,
        "GET",
        "/api/snapshot",
        Some(&format!("127.0.0.1:{}", port.saturating_add(1))),
        Some(&token_2),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(wrong_port_host["error"]["code"], "unauthorized");

    shutdown_server(srv).await;

    let mut restarted_cfg = test_config(&data_dir, &lock_dir);
    restarted_cfg.port = port;
    restarted_cfg.instance_id = "inst-pair-restarted".to_string();
    let srv_restarted = spawn_isolated_pair_server(&root, restarted_cfg).await;
    let restarted_port = srv_restarted.port();
    assert_eq!(restarted_port, port);

    let (st, env_restarted) = send_http(
        restarted_port,
        "GET",
        "/.well-known/afdesk/environment",
        None,
        None,
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(env_restarted["environmentId"], env_id);

    let (st, snap_after_restart) = send_http(
        restarted_port,
        "GET",
        "/api/snapshot",
        None,
        Some(&token_2),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(snap_after_restart.get("seq").is_some());
    let (st, after) = send_http(restarted_port, "GET", search, None, Some(&token_2), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after["hits"], json!([]));
    let (st, _) = send_http(
        restarted_port,
        "GET",
        search,
        None,
        Some(&session_token),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let restarted_url = format!("ws://127.0.0.1:{restarted_port}/ws");
    assert_eq!(
        connect_ws(&restarted_url, Some(&session_token)).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    let mut resumed = connect_ws(&restarted_url, Some(&token_2))
        .await
        .expect("restored session");
    assert_eq!(read_frame(&mut resumed).await["type"], "hello");

    let (st, clear_all) = send_http(
        restarted_port,
        "DELETE",
        "/api/network/devices",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(clear_all["ok"], true);
    assert_revoked(&mut resumed).await;

    let (st, after_clear_all) = send_http(
        restarted_port,
        "GET",
        "/api/snapshot",
        None,
        Some(&token_2),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(after_clear_all["error"]["code"], "unauthorized");

    shutdown_server(srv_restarted).await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn network_status_listening_addresses_candidates_and_allow_loopback_validation() {
    let root = temp_dir("net-dto");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv: RunningServer =
        spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();

    let (st, initial_net) =
        send_http(port, "GET", "/api/network", None, Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK, "get network: {initial_net}");
    assert_eq!(initial_net["remote"], false);
    assert_eq!(initial_net["listening"], "loopback");
    assert_eq!(initial_net["port"], port);
    assert_eq!(
        initial_net["addresses"].as_array().map(Vec::len),
        Some(1),
        "addresses: {initial_net}"
    );
    assert_eq!(initial_net["addresses"][0]["kind"], "local");
    assert_eq!(
        initial_net["addresses"][0]["url"],
        format!("http://127.0.0.1:{port}")
    );
    assert_eq!(initial_net["candidates"], initial_net["addresses"]);

    let (st, bad_mode) = send_http(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "enabled": true, "mode": "loopback" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "conflict mode: {bad_mode}");
    assert_eq!(bad_mode["error"]["code"], "invalid_network_payload");

    let (st, enabled_net) = send_http(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "enabled": true, "bindHost": "192.168.1.44" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "put network on: {enabled_net}");
    assert_eq!(enabled_net["enabled"], true);
    assert_eq!(enabled_net["mode"], "network");
    assert_eq!(enabled_net["listening"], "network");
    assert_eq!(enabled_net["remote"], false);
    assert_eq!(enabled_net["addresses"].as_array().map(Vec::len), Some(2));
    assert_eq!(enabled_net["addresses"][1]["kind"], "lan");
    assert_eq!(
        enabled_net["addresses"][1]["url"],
        format!("http://192.168.1.44:{port}")
    );
    assert_eq!(enabled_net["candidates"], enabled_net["addresses"]);

    let (st, disabled_net) = send_http(
        port,
        "PUT",
        "/api/network",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "put network off: {disabled_net}");
    assert_eq!(disabled_net["enabled"], false);
    assert_eq!(disabled_net["mode"], "loopback");
    assert_eq!(disabled_net["listening"], "loopback");
    assert_eq!(disabled_net["addresses"].as_array().map(Vec::len), Some(1));
    assert_eq!(disabled_net["candidates"].as_array().map(Vec::len), Some(2));

    let (st, bad_loopback_post) = send_http(
        port,
        "POST",
        "/api/network/mobile-pair",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "allowLoopback": "yes" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_loopback_post["error"]["code"],
        "invalid_mobile_pair_payload"
    );

    let (st, bad_loopback_get) = send_http(
        port,
        "GET",
        "/api/network/mobile-pair?allowLoopback=maybe",
        None,
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        bad_loopback_get["error"]["code"],
        "invalid_mobile_pair_payload"
    );

    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}

async fn assert_revoked_with_pre_revoke_cutoff(
    ws: &mut Socket,
    pre_revoke_head_seq: i64,
    pre_revoke_inbox_version_max: u64,
    forbidden_markers: &[&str],
) {
    use tokio_tungstenite::tungstenite::{Error, error::ProtocolError};

    tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                None | Some(Ok(Message::Close(_)) | Err(Error::ConnectionClosed)) => return,
                Some(Err(Error::Protocol(ProtocolError::ResetWithoutClosingHandshake))) => return,
                Some(Err(Error::Io(err))) if err.kind() == std::io::ErrorKind::ConnectionReset => {
                    return;
                }
                Some(Err(err)) => panic!("unexpected websocket error: {err}"),
                Some(Ok(Message::Text(txt))) => {
                    for marker in forbidden_markers {
                        assert!(
                            !txt.contains(marker),
                            "revoked socket leaked post-revoke payload ({marker}): {txt}"
                        );
                    }
                    let frame: Value = serde_json::from_str(&txt).expect("valid json frame");
                    match frame["type"].as_str() {
                        Some("events") => {
                            let events = frame["events"].as_array().expect("events array");
                            assert!(!events.is_empty(), "empty events frame on revoked socket");
                            for ev in events {
                                let seq = ev["seq"].as_i64().expect("event seq");
                                assert!(
                                    seq <= pre_revoke_head_seq,
                                    "revoked socket received post-revoke seq {seq} > {pre_revoke_head_seq}: {ev}"
                                );
                            }
                        }
                        Some("inbox") => {
                            let ver = frame["afInboxVersion"].as_u64().expect("afInboxVersion");
                            assert!(
                                ver <= pre_revoke_inbox_version_max,
                                "revoked socket received post-revoke inbox version {ver} > {pre_revoke_inbox_version_max}: {frame}"
                            );
                        }
                        _ => panic!("revoked socket received unexpected frame: {frame}"),
                    }
                }
                Some(Ok(other)) => panic!("revoked socket received unexpected frame: {other:?}"),
            }
        }
    })
    .await
    .expect("revoked socket still open");
}

async fn wait_post_event_and_inbox(
    socket: &mut Socket,
    pre_revoke_head_seq: i64,
    bot_marker: &str,
    inbox_marker: &str,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut saw_bot = false;
        let mut saw_inbox = false;
        while !(saw_bot && saw_inbox) {
            let frame = read_frame(socket).await;
            if frame["events"].as_array().into_iter().flatten().any(|ev| {
                ev["seq"].as_i64().unwrap_or(0) > pre_revoke_head_seq
                    && ev["payload"]["botId"].as_str() == Some(bot_marker)
            }) {
                saw_bot = true;
            }
            if frame["type"] == "inbox"
                && frame["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|item| item["id"].as_str() == Some(inbox_marker))
            {
                saw_inbox = true;
            }
        }
    })
    .await
    .expect("live socket must receive post-revoke event and inbox frame");
}

async fn drain_pre_revoke_markers(
    socket: &mut Socket,
    pre_revoke_head_seq: i64,
    pre_inbox_marker: &str,
) {
    tokio::time::timeout(Duration::from_secs(5), async {
        let mut saw_seq = false;
        let mut saw_inbox = false;
        while !(saw_seq && saw_inbox) {
            let frame = read_frame(socket).await;
            if frame["events"]
                .as_array()
                .into_iter()
                .flatten()
                .any(|ev| ev["seq"].as_i64().unwrap_or(0) >= pre_revoke_head_seq)
            {
                saw_seq = true;
            }
            if frame["type"] == "inbox"
                && frame["items"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .any(|item| item["id"].as_str() == Some(pre_inbox_marker))
            {
                saw_inbox = true;
            }
        }
    })
    .await
    .expect("pre-revoke markers must arrive before revoke");
}

#[tokio::test]
async fn revoked_ws_separates_pre_revoke_queue_and_blocks_post_revoke_frames() {
    let root = temp_dir("revoke-race-stress");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    srv.set_ws_reconcile_interval(Some(Duration::from_millis(10)));
    let port = srv.port();
    let ws_url = format!("ws://127.0.0.1:{port}/ws");

    let pair_mobile = |name: String, scope: &'static str| async move {
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "allowLoopback": true, "scope": scope })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let code = issued["code"].as_str().expect("pair code");
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            None,
            Some(&json!({
                "code": code,
                "deviceName": name,
                "platform": "android",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        (
            exchanged["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
            exchanged["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
        )
    };

    let (_other_id, other_token) =
        pair_mobile("Observer Phone".to_string(), "mobile:readonly").await;
    let mut ws_other = connect_ws(&ws_url, Some(&other_token))
        .await
        .expect("observer ws");
    let mut ws_owner = connect_ws(&ws_url, Some(TEST_TOKEN))
        .await
        .expect("owner ws");
    assert_eq!(read_frame(&mut ws_other).await["type"], "hello");
    assert_eq!(read_frame(&mut ws_owner).await["type"], "hello");

    for round in 0u64..12 {
        let (device_id, token) =
            pair_mobile(format!("Race Phone {round}"), "mobile:standard").await;
        let (st, t_resp) = send_http(
            port,
            "POST",
            "/api/auth/ws-ticket",
            None,
            Some(&token),
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let ticket = t_resp["ticket"].as_str().expect("ws ticket").to_string();

        let (st, unused_resp) = send_http(
            port,
            "POST",
            "/api/auth/ws-ticket",
            None,
            Some(&token),
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let unused_ticket = unused_resp["ticket"]
            .as_str()
            .expect("unused ticket")
            .to_string();

        let mut ws_direct = connect_ws(&ws_url, Some(&token)).await.expect("direct ws");
        let mut ws_ticket = connect_ws(&format!("{ws_url}?ticket={ticket}"), None)
            .await
            .expect("ticket ws");
        assert_eq!(read_frame(&mut ws_direct).await["type"], "hello");
        assert_eq!(read_frame(&mut ws_ticket).await["type"], "hello");

        let pre_revoke_head_seq = {
            let state = srv.state();
            let db = state.db.as_ref().expect("db");
            let (s, _) = db
                .create_session(
                    &json!({"provider":"claude", "cwd":root}),
                    af_desk_db::UsageInitiatorKind::Unknown,
                )
                .expect("seed pre-revoke session");
            db.append_session_turn_message(
                &s.id,
                "messages",
                &json!({"text":format!("pre-revoke-backlog-{round}")}),
                af_desk_db::write_sessions::TurnOrigin::Host,
            )
            .expect("seed pre-revoke msg");
            db.head_seq().expect("head seq before revoke")
        };
        let pre_inbox_version = round + 1;
        let pre_inbox_marker = format!("pre-inbox-{round}");
        srv.publish_frame(json!({
            "type": "inbox",
            "items": [{ "id": pre_inbox_marker }],
            "afInboxVersion": pre_inbox_version,
        }));

        let drained_before_revoke = round % 2 == 0;
        if drained_before_revoke {
            drain_pre_revoke_markers(&mut ws_direct, pre_revoke_head_seq, &pre_inbox_marker).await;
            drain_pre_revoke_markers(&mut ws_ticket, pre_revoke_head_seq, &pre_inbox_marker).await;
        } else {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        let (st, del_resp) = send_http(
            port,
            "DELETE",
            &format!("/api/network/devices/{device_id}"),
            None,
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(del_resp["revoked"], true);

        let post_marker = format!("post-revoke-bot-{round}");
        let (st, created) = send_http(
            port,
            "POST",
            "/api/bots",
            None,
            Some(TEST_TOKEN),
            Some(&json!({
                "botId": post_marker,
                "slug": post_marker,
                "displayName": format!("Post Revoke {round}"),
                "kind": "specialist",
                "role": "upstream_radar",
                "provider": "claude"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "post revoke bot: {created}");
        let post_inbox_marker = format!("post-inbox-{round}");
        srv.publish_frame(json!({
            "type": "inbox",
            "items": [{ "id": post_inbox_marker }],
            "afInboxVersion": round + 1000,
        }));

        let _ = ws_direct
            .send(Message::text(
                json!({"type":"subscribe","fromSeq":0}).to_string(),
            ))
            .await;
        let _ = ws_ticket
            .send(Message::text(
                json!({"type":"ping","id":"after-revoke"}).to_string(),
            ))
            .await;

        if drained_before_revoke {
            assert_revoked(&mut ws_direct).await;
            assert_revoked(&mut ws_ticket).await;
        } else {
            let forbidden = [post_marker.as_str(), post_inbox_marker.as_str()];
            assert_revoked_with_pre_revoke_cutoff(
                &mut ws_direct,
                pre_revoke_head_seq,
                pre_inbox_version,
                &forbidden,
            )
            .await;
            assert_revoked_with_pre_revoke_cutoff(
                &mut ws_ticket,
                pre_revoke_head_seq,
                pre_inbox_version,
                &forbidden,
            )
            .await;
        }

        wait_post_event_and_inbox(
            &mut ws_other,
            pre_revoke_head_seq,
            &post_marker,
            &post_inbox_marker,
        )
        .await;
        wait_post_event_and_inbox(
            &mut ws_owner,
            pre_revoke_head_seq,
            &post_marker,
            &post_inbox_marker,
        )
        .await;

        assert_eq!(
            connect_ws(&ws_url, Some(&token)).await.err(),
            Some(StatusCode::UNAUTHORIZED)
        );
        assert_eq!(
            connect_ws(&format!("{ws_url}?ticket={unused_ticket}"), None)
                .await
                .err(),
            Some(StatusCode::UNAUTHORIZED)
        );
    }

    expect_pong(&mut ws_other).await;
    expect_pong(&mut ws_owner).await;
    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}

async fn open_sse(port: u16, path: &str, bearer: &str) -> (StatusCode, hyper::body::Incoming) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect sse");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("sse handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(Method::GET)
        .uri(path)
        .header(HOST, format!("127.0.0.1:{port}"))
        .header(AUTHORIZATION, format!("Bearer {bearer}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("sse request");
    let resp = sender.send_request(req).await.expect("send sse request");
    (resp.status(), resp.into_body())
}

async fn read_sse_until(body: &mut hyper::body::Incoming, needle: &str) -> String {
    let mut buf = String::new();
    tokio::time::timeout(Duration::from_secs(5), async {
        while let Some(frame) = body.frame().await {
            let chunk = frame
                .expect("sse frame")
                .into_data()
                .expect("sse data chunk");
            buf.push_str(&String::from_utf8_lossy(&chunk));
            if buf.contains(needle) {
                return;
            }
        }
        panic!("sse stream closed before seeing {needle:?}: {buf}");
    })
    .await
    .expect("sse timeout");
    buf
}

async fn assert_sse_closed_without_data(body: &mut hyper::body::Incoming) {
    let mut trailing = String::new();
    tokio::time::timeout(Duration::from_secs(2), async {
        while let Some(frame) = body.frame().await {
            match frame {
                Ok(frame) => {
                    if let Ok(data) = frame.into_data() {
                        trailing.push_str(&String::from_utf8_lossy(&data));
                    }
                }
                Err(_) => break,
            }
        }
    })
    .await
    .expect("revoked SSE stream still open");
    assert!(
        trailing.is_empty(),
        "revoked SSE stream delivered trailing data: {trailing:?}"
    );
}

#[tokio::test]
async fn mobile_sign_out_terminates_live_ws_and_sse_subscriptions() {
    let root = temp_dir("sign-out-live");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();

    let (st, created_bot) = send_http(
        port,
        "POST",
        "/api/bots",
        None,
        Some(TEST_TOKEN),
        Some(&json!({
            "botId": "bot-signout-c49",
            "slug": "bot-signout-c49",
            "displayName": "Sign-Out Test Bot",
            "kind": "specialist",
            "role": "upstream_radar",
            "provider": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "create bot: {created_bot}");

    let pair_device = |name: &'static str, scope: &'static str| async move {
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            Some(&json!({ "allowLoopback": true, "scope": scope })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let code = issued["code"].as_str().expect("pair code");
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            None,
            Some(&json!({
                "code": code,
                "deviceName": name,
                "platform": "android",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        (
            exchanged["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
            exchanged["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
        )
    };

    let (device_a_id, token_a) = pair_device("Phone A", "mobile:standard").await;
    let (_device_b_id, token_b) = pair_device("Phone B", "mobile:readonly").await;

    let (st, push_reg) = send_http(
        port,
        "POST",
        "/api/mobile/push-token",
        None,
        Some(&token_a),
        Some(&json!({ "platform": "fcm", "token": "fcm-signout-token-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "register push token: {push_reg}");

    let (st, t1_resp) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&token_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ticket_used = t1_resp["ticket"].as_str().expect("ticket 1").to_string();

    let (st, t2_resp) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&token_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ticket_unused = t2_resp["ticket"].as_str().expect("ticket 2").to_string();

    let ws_url = format!("ws://127.0.0.1:{port}/ws");
    let mut ws_a_direct = connect_ws(&ws_url, Some(&token_a))
        .await
        .expect("device A direct ws");
    let mut ws_a_ticket = connect_ws(&format!("{ws_url}?ticket={ticket_used}"), None)
        .await
        .expect("device A ticket ws");
    let mut ws_b = connect_ws(&ws_url, Some(&token_b))
        .await
        .expect("device B ws");
    let mut ws_owner = connect_ws(&ws_url, Some(TEST_TOKEN))
        .await
        .expect("owner ws");
    for socket in [&mut ws_a_direct, &mut ws_a_ticket, &mut ws_b, &mut ws_owner] {
        assert_eq!(read_frame(socket).await["type"], "hello");
        expect_pong(socket).await;
    }

    let (st, mut sse_a_agui) =
        open_sse(port, "/api/ag-ui/bots/bot-signout-c49/stream", &token_a).await;
    assert_eq!(st, StatusCode::OK);
    read_sse_until(&mut sse_a_agui, "bot.created").await;

    let (st, mut sse_a_comp) =
        open_sse(port, "/api/bots/bot-signout-c49/computer/stream", &token_a).await;
    assert_eq!(st, StatusCode::OK);
    read_sse_until(&mut sse_a_comp, "id: g:").await;

    let (st, mut sse_b_agui) =
        open_sse(port, "/api/ag-ui/bots/bot-signout-c49/stream", &token_b).await;
    assert_eq!(st, StatusCode::OK);
    read_sse_until(&mut sse_b_agui, "bot.created").await;

    let (st, sign_out_resp) = send_http(
        port,
        "POST",
        "/api/auth/sign-out",
        Some(&format!("10.0.2.2:{port}")),
        Some(&token_a),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "sign-out: {sign_out_resp}");
    assert_eq!(sign_out_resp["ok"], true);

    let (st, patched) = send_http(
        port,
        "PATCH",
        "/api/bots/bot-signout-c49",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "displayName": "After Sign-Out Update" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "patch bot: {patched}");

    assert_revoked(&mut ws_a_direct).await;
    assert_revoked(&mut ws_a_ticket).await;
    assert_sse_closed_without_data(&mut sse_a_agui).await;
    assert_sse_closed_without_data(&mut sse_a_comp).await;

    let b_sse_chunk = read_sse_until(&mut sse_b_agui, "bot.updated").await;
    assert!(b_sse_chunk.contains("bot-signout-c49"));
    expect_pong(&mut ws_b).await;
    expect_pong(&mut ws_owner).await;

    let (st, _) = send_http(port, "GET", "/api/snapshot", None, Some(&token_a), None).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);
    assert_eq!(
        connect_ws(&ws_url, Some(&token_a)).await.err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    assert_eq!(
        connect_ws(&format!("{ws_url}?ticket={ticket_unused}"), None)
            .await
            .err(),
        Some(StatusCode::UNAUTHORIZED)
    );
    let (st, _) = open_sse(port, "/api/ag-ui/bots/bot-signout-c49/stream", &token_a).await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let push_tokens = srv
        .state()
        .db
        .as_ref()
        .expect("db")
        .list_mobile_push_tokens()
        .expect("list push tokens");
    assert!(
        push_tokens.iter().all(|t| t.device_id != device_a_id),
        "signed-out mobile push token must be removed"
    );

    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}

async fn send_raw_ws_upgrade_full(
    port: u16,
    method: &str,
    path: &str,
    bearer: &str,
) -> (u16, String, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw ws");
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {bearer}\r\nConnection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write ws");
    stream.flush().await.expect("flush ws");
    let mut buf = Vec::new();
    stream.read_to_end(&mut buf).await.expect("read ws");
    let text = String::from_utf8_lossy(&buf).into_owned();
    let (head, body) = text
        .split_once("\r\n\r\n")
        .unwrap_or_else(|| panic!("missing HTTP separator in response: {text:?}"));
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("invalid status line: {head:?}"));
    (status, head.to_string(), body.to_string())
}

async fn send_raw_ws_upgrade_head(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
) -> (u16, String, TcpStream) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let mut stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect raw ws");
    let auth_line = bearer
        .map(|tok| format!("Authorization: Bearer {tok}\r\n"))
        .unwrap_or_default();
    let req = format!(
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n{auth_line}Connection: Upgrade\r\nUpgrade: websocket\r\nSec-WebSocket-Version: 13\r\nSec-WebSocket-Key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).await.expect("write ws");
    stream.flush().await.expect("flush ws");
    let mut buf = Vec::new();
    let mut chunk = [0u8; 1024];
    let sep_pos = loop {
        let n = stream.read(&mut chunk).await.expect("read ws head");
        assert!(n > 0, "unexpected EOF before HTTP header end");
        buf.extend_from_slice(&chunk[..n]);
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
    };
    let head = String::from_utf8_lossy(&buf[..sep_pos]).into_owned();
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .unwrap_or_else(|| panic!("invalid status line: {head:?}"));
    (status, head, stream)
}

#[tokio::test]
async fn c35_mobile_ws_pty_runner_mcp_and_ticket_scope_boundaries_enforce_403_without_side_effects()
{
    use std::os::unix::fs::PermissionsExt;

    let root = temp_dir("c35-ws-scope-403");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    let srv = spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();

    let (st_project, project) = send_http(
        port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "name": "scoped phone", "path": root })),
    )
    .await;
    assert_eq!(st_project, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .unwrap_or_else(|| panic!("project id: {project}"))
        .to_string();

    let pair_token = |scope: String,
                      device_id: String,
                      is_qa_node: bool,
                      project_id: Option<String>| async move {
        let mut req_body = json!({ "allowLoopback": true, "scope": scope });
        if is_qa_node {
            req_body["nodeId"] = json!(device_id);
        }
        if let Some(project_id) = project_id {
            req_body["projectIds"] = json!([project_id]);
        }
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            Some(&req_body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair code failed: {issued}");
        let mut ex_body = json!({
            "code": issued["code"],
            "env": issued["environmentId"],
            "deviceId": device_id,
            "deviceName": device_id,
            "platform": if is_qa_node { "macos" } else { "ios" },
        });
        if is_qa_node {
            ex_body["scope"] = json!("qa:node");
        }
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            None,
            Some(&ex_body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    };

    let readonly_tok = pair_token(
        "mobile:readonly".to_string(),
        "dev-ro-pty".to_string(),
        false,
        None,
    )
    .await;
    let standard_tok = pair_token(
        "mobile:standard".to_string(),
        "dev-std-pty".to_string(),
        false,
        None,
    )
    .await;
    let scoped_readonly_tok = pair_token(
        "mobile:readonly".to_string(),
        "dev-ro-scoped-pty".to_string(),
        false,
        Some(project_id.clone()),
    )
    .await;
    let scoped_standard_tok = pair_token(
        "mobile:standard".to_string(),
        "dev-std-scoped-pty".to_string(),
        false,
        Some(project_id),
    )
    .await;
    let qa_node_tok = pair_token(
        "qa:node".to_string(),
        "qa-node-pty".to_string(),
        true,
        Some("proj-qa-ws".to_string()),
    )
    .await;

    let marker_path = root.join("pty-spawn-marker");
    let marker_bin = root.join("mark-pty.sh");
    fs::write(
        &marker_bin,
        format!(
            "#!/bin/sh\nprintf 'spawned' > '{}'\n",
            marker_path.display()
        ),
    )
    .expect("write marker script");
    fs::set_permissions(&marker_bin, fs::Permissions::from_mode(0o755)).expect("chmod script");
    let pty_path = format!("/ws/pty?command={}&cols=80&rows=24", marker_bin.display());

    let (st_tkt, tkt_body) = send_http(
        port,
        "POST",
        "/api/auth/ws-ticket",
        None,
        Some(&readonly_tok),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st_tkt, StatusCode::OK, "readonly ws-ticket: {tkt_body}");
    let ro_ticket = tkt_body["ticket"]
        .as_str()
        .expect("readonly ws ticket")
        .to_string();
    let pty_with_ticket = format!("{pty_path}&ticket={ro_ticket}");

    let mut owner_shell = connect_ws(
        &format!("ws://127.0.0.1:{port}/ws/pty?command=/bin/sh&cols=80&rows=24"),
        Some(TEST_TOKEN),
    )
    .await
    .expect("owner terminal");
    let ready = tokio::time::timeout(Duration::from_secs(5), owner_shell.next())
        .await
        .expect("ready timeout")
        .expect("ready frame")
        .expect("ready message");
    let ready: Value = serde_json::from_str(
        ready
            .to_text()
            .expect("ready text")
            .strip_prefix('\u{0000}')
            .expect("ready control prefix"),
    )
    .expect("ready json");
    assert_eq!(ready["type"], "pty.ready");
    let opened = tokio::time::timeout(Duration::from_secs(5), owner_shell.next())
        .await
        .expect("opened timeout")
        .expect("opened frame")
        .expect("opened message");
    let opened: Value = serde_json::from_str(
        opened
            .to_text()
            .expect("opened text")
            .strip_prefix('\u{0000}')
            .expect("control frame"),
    )
    .expect("opened json");
    let owner_pty_id = opened["ptyId"].as_str().expect("ptyId");

    for (token, label) in [
        (standard_tok.as_str(), "standard"),
        (scoped_standard_tok.as_str(), "project-scoped standard"),
        (readonly_tok.as_str(), "readonly"),
        (scoped_readonly_tok.as_str(), "project-scoped readonly"),
    ] {
        let (st, body) = send_http(
            port,
            "POST",
            "/api/auth/ws-ticket",
            None,
            Some(token),
            Some(&json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{label} ws-ticket: {body}");
        let ticket = body["ticket"].as_str().expect("ws ticket").to_string();
        let query = pty_path.split_once('?').expect("pty query").1;

        for path in [
            pty_path.clone(),
            format!("{pty_path}&ticket={ticket}"),
            format!("/ws/pty/attach?{query}"),
            format!("/ws/%70ty?{query}"),
            format!("/ws/x/../pty?{query}"),
            format!("/ws/pty?ptyId={owner_pty_id}"),
        ] {
            let (status, head, raw_body) =
                send_raw_ws_upgrade_full(port, "GET", &path, token).await;
            assert_eq!(status, 403, "{label} {path}: {head}\n{raw_body}");
            let parsed: Value = serde_json::from_str(&raw_body)
                .unwrap_or_else(|err| panic!("{label} {path}: {raw_body:?}: {err}"));
            assert_eq!(parsed["error"]["code"], "forbidden", "{label} {path}");

            let (status, head, raw_body) =
                send_raw_ws_upgrade_full(port, "HEAD", &path, token).await;
            assert_eq!(status, 403, "{label} HEAD {path}: {head}");
            assert!(raw_body.is_empty(), "{label} HEAD {path}: {raw_body}");

            let (status, body) = send_http(port, "GET", &path, None, Some(token), None).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{label} plain {path}");
            assert_eq!(body["error"]["code"], "forbidden", "{label} plain {path}");
        }

        for path in [
            format!("{pty_path}&ticket={ticket}"),
            format!("/ws/pty/attach?{query}&ticket={ticket}"),
        ] {
            let (status, head, stream) = send_raw_ws_upgrade_head(port, "GET", &path, None).await;
            drop(stream);
            assert_eq!(status, 401, "{label} ticket only {path}: {head}");
        }

        let mut bearer_ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws"), Some(token))
            .await
            .unwrap_or_else(|status| panic!("{label} /ws must stay open: {status}"));
        assert_eq!(read_frame(&mut bearer_ws).await["type"], "hello", "{label}");
        let mut ticket_ws = connect_ws(&format!("ws://127.0.0.1:{port}/ws?ticket={ticket}"), None)
            .await
            .unwrap_or_else(|status| panic!("{label} /ws?ticket must stay open: {status}"));
        assert_eq!(read_frame(&mut ticket_ws).await["type"], "hello", "{label}");
    }
    assert!(
        !marker_path.exists(),
        "no phone may start a terminal process"
    );
    drop(owner_shell);

    for (path, token, label) in [
        (pty_path.as_str(), readonly_tok.as_str(), "readonly /ws/pty"),
        (
            pty_with_ticket.as_str(),
            readonly_tok.as_str(),
            "readonly /ws/pty?ticket",
        ),
        ("/runner", readonly_tok.as_str(), "readonly /runner"),
        ("/ws/browser", readonly_tok.as_str(), "readonly /ws/browser"),
        (
            "/ws/browser-host",
            readonly_tok.as_str(),
            "readonly /ws/browser-host",
        ),
        ("/runner", standard_tok.as_str(), "standard /runner"),
        (
            "/ws/browser-host",
            standard_tok.as_str(),
            "standard /ws/browser-host",
        ),
        (pty_path.as_str(), qa_node_tok.as_str(), "qa:node /ws/pty"),
        ("/ws", qa_node_tok.as_str(), "qa:node /ws"),
        ("/ws/browser", qa_node_tok.as_str(), "qa:node /ws/browser"),
        ("/runner", qa_node_tok.as_str(), "qa:node /runner"),
    ] {
        let (status, head, raw_body) = send_raw_ws_upgrade_full(port, "GET", path, token).await;
        assert_eq!(status, 403, "{label}: {head}\n{raw_body}");
        let parsed: Value = serde_json::from_str(&raw_body)
            .unwrap_or_else(|err| panic!("{label}: invalid JSON body {raw_body:?}: {err}"));
        assert_eq!(parsed["error"]["code"], "forbidden", "{label}: {parsed}");
    }

    let (head_pty_st, head_pty_hdrs, head_pty_body) =
        send_raw_ws_upgrade_full(port, "HEAD", "/ws/pty", &readonly_tok).await;
    assert_eq!(head_pty_st, 403, "HEAD /ws/pty: {head_pty_hdrs}");
    assert!(head_pty_body.is_empty());

    let (ticket_only_st, ticket_only_head, ticket_only_stream) =
        send_raw_ws_upgrade_head(port, "GET", &pty_with_ticket, None).await;
    drop(ticket_only_stream);
    assert_eq!(
        ticket_only_st, 401,
        "ticket-only /ws/pty must be rejected before upgrade: {ticket_only_head}"
    );

    for (token, label) in [
        (readonly_tok.as_str(), "readonly"),
        (standard_tok.as_str(), "standard"),
        (qa_node_tok.as_str(), "qa:node"),
    ] {
        let (st_rs, rs_body) =
            send_http(port, "GET", "/runner/status", None, Some(token), None).await;
        assert_eq!(
            st_rs,
            StatusCode::FORBIDDEN,
            "{label} /runner/status: {rs_body}"
        );
        assert_eq!(rs_body["error"]["code"], "forbidden");

        let (st_mcp, mcp_body) = send_http(
            port,
            "POST",
            "/mcp",
            None,
            Some(token),
            Some(&json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
        )
        .await;
        assert_eq!(st_mcp, StatusCode::UNAUTHORIZED, "{label} /mcp: {mcp_body}");
        assert_eq!(
            mcp_body["error"]["code"], -32001,
            "{label} /mcp: {mcp_body}"
        );
    }

    assert!(
        !marker_path.exists(),
        "denied scopes must not spawn any PTY process"
    );

    let (st_ro_snap, _) = send_http(
        port,
        "GET",
        "/api/snapshot",
        None,
        Some(&readonly_tok),
        None,
    )
    .await;
    assert_eq!(st_ro_snap, StatusCode::OK);

    let (ro_ws_st, ro_ws_head, ro_ws_stream) =
        send_raw_ws_upgrade_head(port, "GET", "/ws", Some(&readonly_tok)).await;
    drop(ro_ws_stream);
    assert_eq!(
        ro_ws_st, 101,
        "readonly /ws must stay allowed: {ro_ws_head}"
    );

    let (ro_tkt_ws_st, ro_tkt_ws_head, ro_tkt_ws_stream) =
        send_raw_ws_upgrade_head(port, "GET", &format!("/ws?ticket={ro_ticket}"), None).await;
    drop(ro_tkt_ws_stream);
    assert_eq!(
        ro_tkt_ws_st, 101,
        "readonly ws-ticket on /ws must stay allowed: {ro_tkt_ws_head}"
    );

    let (st_qa_health, _) =
        send_http(port, "GET", "/api/health", None, Some(&qa_node_tok), None).await;
    assert_eq!(st_qa_health, StatusCode::OK);

    let (owner_pty_st, owner_pty_head, owner_pty_stream) =
        send_raw_ws_upgrade_head(port, "GET", &pty_path, Some(TEST_TOKEN)).await;
    assert_eq!(
        owner_pty_st, 101,
        "desktop:owner /ws/pty positive control must upgrade: {owner_pty_head}"
    );
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !marker_path.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    drop(owner_pty_stream);
    assert!(
        marker_path.exists(),
        "desktop:owner /ws/pty positive control must execute marker script"
    );

    fs::remove_file(&marker_path).expect("reset marker");
    let ui_authority = format!("{}:{port}", srv.ui_host());
    let mut web_req = format!("ws://127.0.0.1:{port}{pty_path}")
        .into_client_request()
        .expect("web terminal request");
    for (name, value) in [
        ("host", ui_authority.clone()),
        ("origin", format!("http://{ui_authority}")),
        ("cookie", format!("codeden_token_{port}={TEST_TOKEN}")),
    ] {
        web_req
            .headers_mut()
            .insert(name, value.parse().expect("web header"));
    }
    let (web_terminal, _) = tokio_tungstenite::connect_async(web_req)
        .await
        .expect("web owner terminal must open");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while !marker_path.exists() && tokio::time::Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    drop(web_terminal);
    assert!(
        marker_path.exists(),
        "web owner terminal must execute marker script"
    );

    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn readonly_phone_toggles_own_push_token() {
    let root = temp_dir("readonly-push-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let srv = spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();
    let state = srv.state();
    let db = state.db.as_ref().expect("db");

    let pair_session = |scope: String, device_id: String| async move {
        let req_body = json!({ "allowLoopback": true, "scope": scope });
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            Some(&req_body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair code failed: {issued}");
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            None,
            Some(&json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": device_id,
                "deviceName": device_id,
                "platform": "ios",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
        (
            exchanged["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
            exchanged["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
        )
    };

    let (std_id, std_tok) =
        pair_session("mobile:standard".to_string(), "dev-std-e2e".to_string()).await;
    let (ro_id, ro_tok) =
        pair_session("mobile:readonly".to_string(), "dev-ro-e2e".to_string()).await;

    let (st, reg_std) = send_http(
        port,
        "POST",
        "/api/mobile/push-token",
        None,
        Some(&std_tok),
        Some(&json!({ "platform": "apns", "token": "tok-std" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "std push register: {reg_std}");

    let (st, reg_ro) = send_http(
        port,
        "POST",
        "/api/mobile/push-token",
        None,
        Some(&ro_tok),
        Some(&json!({
            "deviceId": std_id,
            "platform": "apns",
            "token": "tok-ro",
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ro push register: {reg_ro}");
    assert_eq!(reg_ro["registered"], true);

    let tokens = db.list_mobile_push_tokens().expect("list tokens");
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == ro_id)
            .map(|t| t.token.as_str()),
        Some("tok-ro")
    );
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == std_id)
            .map(|t| t.token.as_str()),
        Some("tok-std")
    );

    let (st, del_ro) = send_http(
        port,
        "DELETE",
        "/api/mobile/push-token",
        None,
        Some(&ro_tok),
        Some(&json!({ "deviceId": std_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ro push delete: {del_ro}");
    assert_eq!(del_ro["removed"], true);

    let tokens = db.list_mobile_push_tokens().expect("list tokens after del");
    assert!(tokens.iter().all(|t| t.device_id != ro_id));
    assert_eq!(
        tokens
            .iter()
            .find(|t| t.device_id == std_id)
            .map(|t| t.token.as_str()),
        Some("tok-std")
    );

    let std_device_path = format!("/api/mobile/devices/{std_id}");
    for (method, path, body) in [
        (
            "PUT",
            "/api/mobile/push-token",
            Some(json!({ "platform": "apns", "token": "tok-put" })),
        ),
        (
            "POST",
            "/api/mobile/biometric-key",
            Some(json!({ "deviceId": std_id, "publicKey": "KEY_X" })),
        ),
        ("DELETE", std_device_path.as_str(), None),
    ] {
        let (st, refused) = send_http(port, method, path, None, Some(&ro_tok), body.as_ref()).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {refused}");
    }

    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn readonly_phone_reads_scoped_compare_diff() {
    let root = temp_dir("readonly-compare-diff-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo_a = root.join("repo-a");
    let repo_b = root.join("repo-b");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&repo_a).expect("mkdir repo-a");
    fs::create_dir_all(&repo_b).expect("mkdir repo-b");

    let run_git = |dir: &Path, args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "commit.gpgsign=false",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
        String::from_utf8(out.stdout).expect("utf8")
    };

    run_git(&repo_a, &["init"]);
    fs::write(repo_a.join("file.txt"), "from-s1\n").expect("write s1");
    run_git(&repo_a, &["add", "file.txt"]);
    run_git(&repo_a, &["commit", "-m", "s1"]);
    let sha_s1 = run_git(&repo_a, &["rev-parse", "HEAD"]).trim().to_string();
    fs::write(repo_a.join("file.txt"), "base\n").expect("write base");
    run_git(&repo_a, &["add", "file.txt"]);
    run_git(&repo_a, &["commit", "-m", "base"]);
    fs::write(repo_a.join("file.txt"), "from-s2\n").expect("write s2");

    run_git(&repo_b, &["init"]);
    fs::write(repo_b.join("other.txt"), "other-proj\n").expect("write other");
    run_git(&repo_b, &["add", "other.txt"]);
    run_git(&repo_b, &["commit", "-m", "other"]);

    let srv = spawn_isolated_pair_server(&root, test_config(&data_dir, &lock_dir)).await;
    let port = srv.port();

    let (st_a, proj_a_resp) = send_http(
        port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "name": "proj-a", "path": repo_a.display().to_string() })),
    )
    .await;
    assert_eq!(st_a, StatusCode::CREATED, "{proj_a_resp}");
    let proj_a_id = proj_a_resp["project"]["id"]
        .as_str()
        .or_else(|| proj_a_resp["id"].as_str())
        .expect("proj_a id")
        .to_string();

    let (st_b, proj_b_resp) = send_http(
        port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "name": "proj-b", "path": repo_b.display().to_string() })),
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED, "{proj_b_resp}");
    let proj_b_id = proj_b_resp["project"]["id"]
        .as_str()
        .or_else(|| proj_b_resp["id"].as_str())
        .expect("proj_b id")
        .to_string();

    let state = srv.state();
    let db = state.db.as_ref().expect("db");
    let (s1, _) = db
        .create_session(
            &json!({
                "projectId": proj_a_id,
                "role": "agent",
                "cwd": repo_a.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let s1_cp0 = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&s1.id, 0);
    run_git(&repo_a, &["update-ref", &s1_cp0, &sha_s1]);
    let (s2, _) = db
        .create_session(
            &json!({
                "projectId": proj_a_id,
                "role": "agent",
                "cwd": repo_a.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");
    let (s_other, _) = db
        .create_session(
            &json!({
                "projectId": proj_b_id,
                "role": "agent",
                "cwd": repo_b.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s_other");
    let cp_at = "2026-12-25T00:00:00Z";
    db.insert_session_checkpoint(&s1.id, 0, &s1_cp0, &sha_s1, None, cp_at)
        .expect("insert cp");

    let pair_session = |scope: String, device_id: String, project_ids: Option<Vec<String>>| async move {
        let mut req_body = json!({ "allowLoopback": true, "scope": scope });
        if let Some(pids) = project_ids {
            req_body["projectIds"] = json!(pids);
        }
        let (st, issued) = send_http(
            port,
            "POST",
            "/api/network/mobile-pair",
            None,
            Some(TEST_TOKEN),
            Some(&req_body),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair code failed: {issued}");
        let (st, exchanged) = send_http(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            None,
            Some(&json!({
                "code": issued["code"],
                "env": issued["environmentId"],
                "deviceId": device_id,
                "deviceName": device_id,
                "platform": "ios",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    };

    let std_tok = pair_session(
        "mobile:standard".to_string(),
        "dev-std-diff-e2e".to_string(),
        None,
    )
    .await;
    let ro_tok = pair_session(
        "mobile:readonly".to_string(),
        "dev-ro-diff-e2e".to_string(),
        Some(vec![proj_a_id.clone()]),
    )
    .await;

    let s2_diff_path = format!("/api/sessions/{}/diff", s2.id);
    let (st, uncomm) = send_http(
        port,
        "POST",
        &s2_diff_path,
        None,
        Some(&ro_tok),
        Some(&json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ro uncommitted diff: {uncomm}");
    assert!(
        uncomm["diff"]
            .as_str()
            .is_some_and(|d| d.contains("+from-s2")),
        "{uncomm}"
    );

    let (st, cmp_ok) = send_http(
        port,
        "POST",
        &s2_diff_path,
        None,
        Some(&ro_tok),
        Some(&json!({ "kind": "compare", "sessionId": s1.id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ro compare diff: {cmp_ok}");
    assert_eq!(
        cmp_ok["scope"],
        json!({ "kind": "compare", "sessionId": s1.id })
    );
    assert_eq!(
        cmp_ok["against"],
        json!({ "sessionId": s1.id, "index": 0, "at": cp_at })
    );
    let cmp_diff = cmp_ok["diff"].as_str().expect("compare diff str");
    assert!(cmp_diff.contains("-from-s1"), "{cmp_diff}");
    assert!(cmp_diff.contains("+from-s2"), "{cmp_diff}");
    assert!(!cmp_diff.contains("-base"), "{cmp_diff}");

    let (st, foreign_sess) = send_http(
        port,
        "POST",
        &format!("/api/sessions/{}/diff", s_other.id),
        None,
        Some(&ro_tok),
        Some(&json!({})),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "ro foreign session diff: {foreign_sess}"
    );
    assert_eq!(
        foreign_sess["error"]["code"], "session_not_found",
        "{foreign_sess}"
    );

    let (st, cmp_foreign) = send_http(
        port,
        "POST",
        &s2_diff_path,
        None,
        Some(&ro_tok),
        Some(&json!({ "kind": "compare", "sessionId": s_other.id })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "ro compare foreign: {cmp_foreign}"
    );
    assert_eq!(
        cmp_foreign["error"]["code"], "session_not_found",
        "{cmp_foreign}"
    );

    let (st, cmp_std_cross) = send_http(
        port,
        "POST",
        &s2_diff_path,
        None,
        Some(&std_tok),
        Some(&json!({ "kind": "compare", "sessionId": s_other.id })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "std compare cross project: {cmp_std_cross}"
    );
    assert_eq!(
        cmp_std_cross["error"]["code"], "different_project",
        "{cmp_std_cross}"
    );

    let scoped_std_tok = pair_session(
        "mobile:standard".to_string(),
        "dev-std-scoped-diff-e2e".to_string(),
        Some(vec![proj_a_id.clone()]),
    )
    .await;

    fs::write(repo_b.join("secret-untracked.txt"), "secret-data\n").expect("write secret");
    fs::write(repo_b.join("other.txt"), "secret-tracked\n").expect("edit tracked");
    let (s_spoof, _) = db
        .create_session(
            &json!({
                "projectId": proj_a_id,
                "role": "agent",
                "cwd": repo_b.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create spoof session");
    let spoof_diff_path = format!("/api/sessions/{}/diff", s_spoof.id);
    for (label, tok) in [
        ("ro", ro_tok.as_str()),
        ("scoped_std", scoped_std_tok.as_str()),
    ] {
        let (st, refused) = send_http(
            port,
            "POST",
            &spoof_diff_path,
            None,
            Some(tok),
            Some(&json!({})),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{label} spoofed repo diff: {refused}"
        );
        assert_eq!(
            refused["error"]["code"], "project_forbidden",
            "{label}: {refused}"
        );
        let serialized = refused.to_string();
        assert!(!serialized.contains("secret-data"), "{serialized}");
        assert!(!serialized.contains("secret-tracked"), "{serialized}");
    }

    let nongit = root.join("nongit");
    fs::create_dir_all(&nongit).expect("mkdir nongit");
    let (s_nongit, _) = db
        .create_session(
            &json!({
                "projectId": proj_a_id,
                "role": "agent",
                "cwd": nongit.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create nongit session");
    let nongit_diff_path = format!("/api/sessions/{}/diff", s_nongit.id);
    for target in [s_other.id.as_str(), "missing-session-e2e"] {
        let (st, resp) = send_http(
            port,
            "POST",
            &nongit_diff_path,
            None,
            Some(&ro_tok),
            Some(&json!({ "kind": "compare", "sessionId": target })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND, "target={target}: {resp}");
        assert_eq!(resp["error"]["code"], "session_not_found", "{resp}");
    }

    for (label, tok) in [
        ("ro", ro_tok.as_str()),
        ("scoped_std", scoped_std_tok.as_str()),
    ] {
        let (st, refused) = send_http(
            port,
            "POST",
            &s2_diff_path,
            None,
            Some(tok),
            Some(&json!({ "kind": "fromRef", "fromRef": s1_cp0 })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{label} foreign fromRef: {refused}"
        );
        assert_eq!(refused["error"]["code"], "forbidden", "{label}: {refused}");
    }

    fs::write(repo_a.join("both.txt"), "cp-both\n").expect("write cp both");
    run_git(&repo_a, &["add", "both.txt"]);
    run_git(&repo_a, &["commit", "-m", "cp-both"]);
    let sha_cp_u = run_git(&repo_a, &["rev-parse", "HEAD"]).trim().to_string();
    let s1_cp1 = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&s1.id, 1);
    run_git(&repo_a, &["update-ref", &s1_cp1, &sha_cp_u]);
    run_git(&repo_a, &["rm", "--cached", "both.txt"]);
    run_git(&repo_a, &["commit", "-m", "untrack-both"]);
    fs::write(repo_a.join("both.txt"), "wt-both\n").expect("write wt both");
    fs::write(repo_a.join("only_s2.txt"), "new-untracked\n").expect("write only_s2");
    db.insert_session_checkpoint(&s1.id, 1, &s1_cp1, &sha_cp_u, None, "2026-12-25T00:01:00Z")
        .expect("insert cp 1");
    let (st, cmp_u) = send_http(
        port,
        "POST",
        &s2_diff_path,
        None,
        Some(&ro_tok),
        Some(&json!({ "kind": "compare", "sessionId": s1.id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "ro compare untracked: {cmp_u}");
    let cmp_u_diff = cmp_u["diff"].as_str().expect("diff str");
    assert!(cmp_u_diff.contains("-cp-both"), "{cmp_u_diff}");
    assert!(cmp_u_diff.contains("+wt-both"), "{cmp_u_diff}");
    assert!(cmp_u_diff.contains("+new-untracked"), "{cmp_u_diff}");
    let cmp_u_files = cmp_u["files"].as_array().expect("files array");
    let both_rows: Vec<&Value> = cmp_u_files
        .iter()
        .filter(|f| f["path"] == "both.txt")
        .collect();
    assert_eq!(both_rows.len(), 1, "{cmp_u_files:?}");
    assert_eq!(both_rows[0]["change"], "modify", "{cmp_u_files:?}");
    let only_rows: Vec<&Value> = cmp_u_files
        .iter()
        .filter(|f| f["path"] == "only_s2.txt")
        .collect();
    assert_eq!(only_rows.len(), 1, "{cmp_u_files:?}");
    assert_eq!(only_rows[0]["change"], "add", "{cmp_u_files:?}");

    let mono = root.join("mono");
    let mono_a = mono.join("proj_a");
    let mono_b = mono.join("proj_b");
    fs::create_dir_all(&mono_a).expect("mkdir mono_a");
    fs::create_dir_all(&mono_b).expect("mkdir mono_b");
    run_git(&mono, &["init"]);
    run_git(&mono, &["config", "diff.relative", "true"]);
    fs::write(mono_a.join("a.txt"), "base-a\n").expect("write base a");
    fs::write(mono_b.join("b.txt"), "base-b\n").expect("write base b");
    run_git(&mono, &["add", "."]);
    run_git(&mono, &["commit", "-m", "mono-init"]);
    let mono_cp_sha = run_git(&mono, &["rev-parse", "HEAD"]).trim().to_string();
    fs::write(mono_a.join("a.txt"), "edit-a\n").expect("edit a");
    fs::write(mono_a.join("a_new.txt"), "new-a\n").expect("new a");
    fs::write(mono_b.join("b.txt"), "secret-mono-b-edit\n").expect("edit b");
    fs::write(mono_b.join("b_new.txt"), "secret-mono-b-new\n").expect("new b");

    let (st_ma, mono_a_resp) = send_http(
        port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "name": "mono-a", "path": mono_a.display().to_string() })),
    )
    .await;
    assert_eq!(st_ma, StatusCode::CREATED, "{mono_a_resp}");
    let mono_a_id = mono_a_resp["project"]["id"]
        .as_str()
        .or_else(|| mono_a_resp["id"].as_str())
        .expect("mono_a id")
        .to_string();

    let (st_mb, mono_b_resp) = send_http(
        port,
        "POST",
        "/api/projects",
        None,
        Some(TEST_TOKEN),
        Some(&json!({ "name": "mono-b", "path": mono_b.display().to_string() })),
    )
    .await;
    assert_eq!(st_mb, StatusCode::CREATED, "{mono_b_resp}");

    let (s_mono_cp, _) = db
        .create_session(
            &json!({
                "projectId": mono_a_id,
                "role": "agent",
                "cwd": mono_a.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create mono cp session");
    let mono_cp_ref =
        af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&s_mono_cp.id, 0);
    run_git(&mono, &["update-ref", &mono_cp_ref, &mono_cp_sha]);
    db.insert_session_checkpoint(
        &s_mono_cp.id,
        0,
        &mono_cp_ref,
        &mono_cp_sha,
        None,
        "2026-12-25T00:02:00Z",
    )
    .expect("insert mono cp");

    let (s_mono_a, _) = db
        .create_session(
            &json!({
                "projectId": mono_a_id,
                "role": "agent",
                "cwd": mono_a.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create mono a session");
    let (s_mono_spoof_b, _) = db
        .create_session(
            &json!({
                "projectId": mono_a_id,
                "role": "agent",
                "cwd": mono_b.display().to_string()
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create mono spoof b session");

    let mono_ro_tok = pair_session(
        "mobile:readonly".to_string(),
        "dev-mono-ro".to_string(),
        Some(vec![mono_a_id.clone()]),
    )
    .await;
    let mono_std_tok = pair_session(
        "mobile:standard".to_string(),
        "dev-mono-std".to_string(),
        Some(vec![mono_a_id.clone()]),
    )
    .await;

    let mono_a_diff_path = format!("/api/sessions/{}/diff", s_mono_a.id);
    for (label, tok) in [
        ("mono_ro", mono_ro_tok.as_str()),
        ("mono_std", mono_std_tok.as_str()),
    ] {
        for payload in [
            json!({}),
            json!({ "kind": "compare", "sessionId": s_mono_cp.id }),
        ] {
            let (st, resp) = send_http(
                port,
                "POST",
                &mono_a_diff_path,
                None,
                Some(tok),
                Some(&payload),
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{label} {payload}: {resp}");
            let serialized = resp.to_string();
            assert!(serialized.contains("proj_a/a.txt"), "{label}: {serialized}");
            assert!(
                serialized.contains("proj_a/a_new.txt"),
                "{label}: {serialized}"
            );
            assert!(!serialized.contains("proj_b/"), "{label}: {serialized}");
            assert!(
                !serialized.contains("secret-mono-b"),
                "{label}: {serialized}"
            );
        }

        let (st, spoof_cmp) = send_http(
            port,
            "POST",
            &mono_a_diff_path,
            None,
            Some(tok),
            Some(&json!({ "kind": "compare", "sessionId": s_mono_spoof_b.id })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "{label} spoof compare target: {spoof_cmp}"
        );
        assert_eq!(
            spoof_cmp["error"]["code"], "project_forbidden",
            "{spoof_cmp}"
        );
    }

    shutdown_server(srv).await;
    let _ = fs::remove_dir_all(&root);
}
