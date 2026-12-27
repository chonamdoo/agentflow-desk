use af_desk_db::DeskDb;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use crate::routes_personal_assist::real_router_test_helpers::{
    REAL_TOKEN, TempRoot, every_route, real_request, total_rows,
};

#[tokio::test]
async fn real_http_router_returns_503_by_default_without_writing() {
    let root = TempRoot(std::env::temp_dir().join(format!(
        "af-pa-1082-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    )));
    let data_dir = root.0.join("data");
    for dir in ["home", "data", "discovery-home", "discovery-bin"] {
        std::fs::create_dir_all(root.0.join(dir)).expect("mkdir");
    }
    let config = crate::config::Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: REAL_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.0.join("home"),
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.0.0-test".to_string(),
        instance_id: "pa-1082-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: crate::config::HostMode::Normal,
        resume_cmd: None,
    };
    let server = crate::server::spawn_server_with_isolated_discovery(
        config,
        root.0.join("discovery-home"),
        root.0.join("discovery-bin"),
        true,
    )
    .await
    .expect("spawn server");
    let port = server.local_addr.port();
    let (status, snapshot) = real_request(port, &Method::GET, "/api/snapshot", &Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    assert_eq!(
        snapshot["capabilities"]["items"]["personal_assist.reply_style"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    for (method, path, query, body) in every_route() {
        let uri = match query {
            Some(q) => format!("/api{path}?{q}"),
            None => format!("/api{path}"),
        };
        let (status, resp) = real_request(port, &method, &uri, &body).await;
        assert_eq!(
            status,
            StatusCode::SERVICE_UNAVAILABLE,
            "{method} {uri}: {resp}"
        );
        assert_eq!(resp["error"]["code"], "capability_unavailable", "{uri}");
        assert_eq!(
            resp["error"]["capability"], "personal_assist.reply_style",
            "{uri}"
        );
        assert_eq!(resp["error"]["reason"], "disabled", "{uri}");
    }
    server.shutdown().await;
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    assert_eq!(total_rows(&db), 0);
}
