#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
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
    let dir = std::env::temp_dir().join(format!("af-desk-think-{label}-{nanos}"));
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

#[tokio::test]
async fn post_sessions_persists_and_round_trips_think_mode_and_lens_and_rejects_invalid() {
    let temp = unique_temp_dir("http");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "think-http-test-token-0123456789";
    let config = Config {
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
        instance_id: "think-inst".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let port = srv.port();

    let (proj_st, proj_body) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "think-proj",
            "path": proj_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED, "body={proj_body}");
    let proj_id = proj_body["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    for (mode, lens) in [
        ("ideation", "free_brainstorm"),
        ("ideation", "devils_advocate"),
        ("ideation", "decision_2x2"),
        ("doc", "writing_planning"),
        ("general", "life_career_ops"),
    ] {
        let (st, created) = http_req(
            port,
            token,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": null,
                "role": "agent",
                "provider": "claude",
                "sessionMode": mode,
                "lens": lens
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "body={created}");
        let sid = created["sessionId"]
            .as_str()
            .or_else(|| created["session"]["id"].as_str())
            .expect("session id");
        assert_eq!(created["session"]["sessionMode"], json!(mode));
        assert_eq!(created["session"]["lens"], json!(lens));

        let (get_st, detail) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{sid}"),
            None,
        )
        .await;
        assert_eq!(get_st, StatusCode::OK, "detail={detail}");
        assert_eq!(detail["session"]["sessionMode"], json!(mode));
        assert_eq!(detail["session"]["lens"], json!(lens));
    }

    let (snap_st, snap_body) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK, "snap={snap_body}");
    let sessions = snap_body["sessions"].as_array().expect("snapshot sessions");
    assert!(
        sessions.iter().any(|s| {
            s["sessionMode"] == json!("ideation") && s["lens"] == json!("decision_2x2")
        })
    );

    for (bad_body, expected_code) in [
        (
            json!({ "provider": "claude", "role": "agent", "sessionMode": "invalid_mode" }),
            "invalid_session_mode",
        ),
        (
            json!({
                "provider": "claude",
                "role": "agent",
                "sessionMode": "code",
                "lens": "decision_2x2"
            }),
            "invalid_session_mode",
        ),
        (
            json!({
                "provider": "claude",
                "role": "agent",
                "sessionMode": "ideation",
                "lens": "bad_lens"
            }),
            "invalid_lens",
        ),
        (
            json!({
                "projectId": proj_id,
                "provider": "claude",
                "role": "agent",
                "sessionMode": "ideation",
                "lens": "free_brainstorm"
            }),
            "invalid_session_mode",
        ),
        (
            json!({
                "projectId": null,
                "provider": "claude",
                "role": "pm",
                "sessionMode": "general",
                "lens": "free_brainstorm"
            }),
            "invalid_session_mode",
        ),
    ] {
        let (bad_st, bad_resp) =
            http_req(port, token, Method::POST, "/api/sessions", Some(bad_body)).await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST, "resp={bad_resp}");
        assert_eq!(bad_resp["error"]["code"], json!(expected_code));
    }

    let (pm_masked_st, pm_masked) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "pm",
            "provider": "claude",
            "sessionMode": null,
            "lens": null,
            "startMeta": {
                "sessionMode": "ideation",
                "session_mode": "doc",
                "lens": "decision_2x2",
                "meta": {
                    "sessionMode": "general",
                    "lens": "free_brainstorm"
                }
            }
        })),
    )
    .await;
    assert_eq!(pm_masked_st, StatusCode::CREATED, "body={pm_masked}");
    assert_eq!(pm_masked["session"]["sessionMode"], Value::Null);
    assert_eq!(pm_masked["session"]["lens"], Value::Null);

    let (code_masked_st, code_masked) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": null,
            "role": "agent",
            "provider": "claude",
            "sessionMode": "code",
            "lens": null,
            "startMeta": {
                "meta": {
                    "sessionMode": "ideation",
                    "lens": "decision_2x2"
                }
            }
        })),
    )
    .await;
    assert_eq!(code_masked_st, StatusCode::CREATED, "body={code_masked}");
    assert_eq!(code_masked["session"]["sessionMode"], json!("code"));
    assert_eq!(code_masked["session"]["lens"], Value::Null);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}
