use crate::support::http_req_with_bearer;
use std::fs;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::vault::{InMemoryKeyStore, MapEnvLookup, ServerVault};

use hyper::{Method, StatusCode};

use serde_json::{Value, json};

use tokio::net::TcpStream;
use url::Url;

pub const TOKEN: &str = "channels-connectors-p3-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

pub fn temp_root(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-conn-p3-{label}-{}-{}-{nanos}",
        std::process::id(),
        SEQ.fetch_add(1, Ordering::Relaxed)
    ));
    fs::create_dir_all(&root).expect("mkdir temp root");
    root
}

pub async fn spawn_test_server(
    root: &Path,
    keystore: Arc<InMemoryKeyStore>,
) -> (RunningServer, Arc<ServerVault>, PathBuf) {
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
        shadow_log: Some(root.join("shadow.jsonl")),
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.7.14-conn-p3".to_string(),
        instance_id: "conn-p3-inst".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let server = spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
        .await
        .expect("spawn server");
    let vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        keystore,
        Arc::new(MapEnvLookup::empty()),
    ));
    let _ = vault.load_persisted();
    server.replace_test_vault(Arc::clone(&vault));
    (server, vault, data_dir)
}

pub async fn post(s: &RunningServer, cid: &str, action: &str, body: Value) -> (StatusCode, Value) {
    http_req_with_bearer(
        s.port(),
        Method::POST,
        &format!("/api/connectors/{cid}/oauth/{action}"),
        TOKEN,
        Some(body),
    )
    .await
    .unwrap()
}

pub async fn start(s: &RunningServer, cid: &str, remember: bool) -> Value {
    let (status, data) = post(
        s,
        cid,
        "start",
        json!({"kind":"gmail","personal":true,"clientId":"test-client","rememberSecrets":remember}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let url = Url::parse(data["authorizeUrl"].as_str().unwrap()).unwrap();
    assert!(
        url.query_pairs()
            .any(|(k, v)| k == "code_challenge_method" && v == "S256")
    );
    assert!(data["session"].is_string());
    assert!(!url.as_str().contains(data["session"].as_str().unwrap()));
    data
}

pub async fn callback(data: &Value, state: &str, code: &str) -> StatusCode {
    send_return(data, &format!("state={state}&code={code}")).await
}
pub async fn send_return(data: &Value, query: &str) -> StatusCode {
    let url = Url::parse(data["redirectUri"].as_str().unwrap()).unwrap();
    assert_eq!(url.host_str(), Some("127.0.0.1"));
    let port = url.port().unwrap();
    let stream = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
    let (mut send, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .unwrap();
    tokio::spawn(connection);
    let req = http::Request::get(format!("{}?{query}", url.path()))
        .header("host", format!("127.0.0.1:{port}"))
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .unwrap();
    send.send_request(req).await.unwrap().status()
}

pub fn completion(start: &Value) -> Value {
    json!({"personal":true,"state":start["state"],"session":start["session"]})
}

pub async fn connect(
    s: &RunningServer,
    cid: &str,
    code: &str,
    remember: bool,
) -> (StatusCode, Value) {
    let flow = start(s, cid, remember).await;
    assert_eq!(
        callback(&flow, flow["state"].as_str().unwrap(), code).await,
        StatusCode::OK
    );
    let result = post(s, cid, "complete", completion(&flow)).await;
    assert_eq!(
        post(s, cid, "complete", completion(&flow)).await.0,
        StatusCode::CONFLICT
    );
    assert!(!result.1.to_string().contains("MOCK_"));
    result
}

pub async fn link(s: &RunningServer, cid: &str, code: &str, remember: bool) -> Value {
    let (status, data) = connect(s, cid, code, remember).await;
    assert_eq!(status, StatusCode::OK, "{data}");
    assert_eq!(data["remembered"], remember);
    assert_eq!(data["scopes"][0], "openid");
    assert!(data["connectionId"].is_string());
    json!({"connectionId":data["connectionId"]})
}
