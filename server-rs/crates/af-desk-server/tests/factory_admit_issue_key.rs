#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-factory-admit-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn test_config(root: &Path, token: &str) -> Config {
    let lock_home = root.join("home");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "admit-inst".to_string(),
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
        attach_port: None,
    }
}

#[tokio::test]
async fn admitting_the_same_issue_twice_returns_conflict_with_stable_code() {
    let root = unique_temp_dir("issue-key");
    let repo = root.join("repo");
    fs::create_dir_all(repo.join(".git")).expect("mkdir git");
    let token = "admit-issue-token-0123456789abcdef";
    let srv = spawn_server(test_config(&root, token), None)
        .await
        .expect("spawn server");
    let port = srv.port();

    let (st, created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "Admit Proj", "path": repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = created["project"]["id"].as_str().expect("pid").to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "factory": { "enabled": true } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let admit = |id: &'static str, work_key: &'static str| {
        let path = format!("/api/projects/{pid}/factory/admit");
        async move {
            http_req(
                port,
                token,
                Method::POST,
                &path,
                Some(json!({ "id": id, "workKey": work_key, "stage": "queued" })),
            )
            .await
        }
    };

    let (st, _) = admit("item-a", "issue:7").await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, dup) = admit("item-b", "issue:7").await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup}");
    assert_eq!(dup["error"]["code"], "factory_item_work_key_exists");

    let (st, _) = admit("item-a", "issue:7").await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = admit("item-w1", "work").await;
    assert_eq!(st, StatusCode::CREATED);
    let (st, _) = admit("item-w2", "work").await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, state) = http_req(
        port,
        token,
        Method::GET,
        &format!("/api/projects/{pid}/factory"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let ids: Vec<&str> = state["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter_map(|i| i["id"].as_str())
        .collect();
    assert!(ids.contains(&"item-a"), "{ids:?}");
    assert!(!ids.contains(&"item-b"), "{ids:?}");

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}
