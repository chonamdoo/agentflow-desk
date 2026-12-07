#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use chrono::Utc;
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "g48-settings-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    server: RunningServer,
    data_dir: PathBuf,
    root: PathBuf,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-g48-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let lock_home = root.join("home");
        let data_dir = root.join("data");
        let discovery_home = root.join("discovery-home");
        let discovery_bin = root.join("discovery-bin");
        fs::create_dir_all(&lock_home).expect("mkdir lock home");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&discovery_home).expect("mkdir discovery home");
        fs::create_dir_all(&discovery_bin).expect("mkdir discovery bin");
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
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "1.2.0".to_string(),
            instance_id: "g48-inst".to_string(),
            attach_port: None,
            headless_host: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, discovery_home, discovery_bin, true)
                .await
                .expect("spawn server");
        Self {
            server,
            data_dir,
            root,
        }
    }

    fn port(&self) -> u16 {
        self.server.port()
    }

    async fn shutdown(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

async fn api_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

#[tokio::test]
async fn g48_image_engines_reports_real_availability_overrides_and_daily_usage() {
    let h = Harness::start("images").await;
    let project_dir = h.root.join("proj-img");
    fs::create_dir_all(&project_dir).expect("mkdir proj");

    let (st, proj) = api_req(
        h.port(),
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "ImgProj", "path": project_dir.display().to_string() })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();

    let (st, initial) = api_req(h.port(), Method::GET, "/api/images/engines", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    let engines = initial["engines"].as_array().expect("engines array");
    assert_eq!(engines.len(), 3, "{initial}");
    assert!(
        engines
            .iter()
            .all(|e| e["available"].as_bool() == Some(false)),
        "expected all unavailable initially: {initial}"
    );
    assert!(initial["active"]["engine"].is_null(), "{initial}");
    assert_eq!(initial["dailyCap"], json!(50));
    assert_eq!(initial["usage"]["total"], json!(0));

    let (st, _) = api_req(
        h.port(),
        Method::PUT,
        "/api/secrets/gemini.apiKey",
        Some(json!({ "value": "gem-test-key-0001" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, after_gem) = api_req(h.port(), Method::GET, "/api/images/engines", None).await;
    assert_eq!(st, StatusCode::OK, "{after_gem}");
    assert_eq!(
        after_gem["active"]["engine"],
        json!("gemini"),
        "{after_gem}"
    );
    assert_eq!(after_gem["engines"][1]["id"], json!("gemini"));
    assert_eq!(after_gem["engines"][1]["available"], json!(true));

    let (st, _) = api_req(
        h.port(),
        Method::PUT,
        "/api/secrets/openai.apiKey",
        Some(json!({ "value": "sk-test-openai-0001" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, _) = api_req(
        h.port(),
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "imageGeneration": {
                "engine": "openai",
                "dailyCap": 25,
                "projects": {
                    project_id.clone(): { "engine": "gemini", "dailyCap": 10 }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, global_res) = api_req(h.port(), Method::GET, "/api/images/engines", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(global_res["active"]["engine"], json!("openai"));
    assert_eq!(global_res["dailyCap"], json!(25));

    let (st, proj_res) = api_req(
        h.port(),
        Method::GET,
        &format!("/api/images/engines?projectId={project_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(proj_res["active"]["engine"], json!("gemini"));
    assert_eq!(proj_res["dailyCap"], json!(10));

    let db = DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("open db");
    let now_iso = Utc::now().to_rfc3339();
    let pid_c = project_id.clone();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES (?1, 'image', 'a.png', 'image/png', 'artifacts/a.png', 100, ?2, NULL, ?3)",
            ["art-img-1", pid_c.as_str(), now_iso.as_str()],
        )?;
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES (?1, 'file', 'b.txt', 'text/plain', 'artifacts/b.txt', 10, ?2, NULL, ?3)",
            ["art-file-1", pid_c.as_str(), now_iso.as_str()],
        )?;
        conn.execute(
            "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, session_id, created_at)
             VALUES (?1, 'image', 'old.png', 'image/png', 'artifacts/old.png', 100, ?2, NULL, '2020-01-01T00:00:00Z')",
            ["art-img-old", pid_c.as_str()],
        )?;
        Ok(())
    })
    .expect("seed artifacts");
    drop(db);

    let (st, with_usage) = api_req(
        h.port(),
        Method::GET,
        &format!("/api/images/engines?projectId={project_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{with_usage}");
    assert_eq!(with_usage["usage"]["total"], json!(1), "{with_usage}");
    assert_eq!(
        with_usage["usage"]["byProject"][&project_id],
        json!(1),
        "{with_usage}"
    );

    let (st, _) = api_req(
        h.port(),
        Method::PATCH,
        "/api/settings",
        Some(json!({ "providers": { "disabled": ["gemini"] } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, disabled_proj) = api_req(
        h.port(),
        Method::GET,
        &format!("/api/images/engines?projectId={project_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        disabled_proj["active"]["engine"].is_null(),
        "{disabled_proj}"
    );
    assert_eq!(disabled_proj["engines"][1]["available"], json!(false));

    let (snap_st, snap) = api_req(h.port(), Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    let img_test_state = snap["capabilities"]["items"]["images.connection_test"]["state"]
        .as_str()
        .unwrap_or("unavailable");
    let (st, test_cap) = api_req(
        h.port(),
        Method::POST,
        "/api/images/test",
        Some(json!({ "projectId": project_id })),
    )
    .await;
    if img_test_state == "available" {
        assert_ne!(test_cap["error"]["code"], json!("capability_unavailable"));
    } else {
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED, "{test_cap}");
        assert_eq!(test_cap["error"]["code"], json!("capability_unavailable"));
        assert_eq!(
            test_cap["error"]["capability"],
            json!("images.connection_test")
        );
    }

    h.shutdown().await;
}

#[tokio::test]
async fn g48_updates_and_notes_read_settings_cache_and_changelog_honestly() {
    let h = Harness::start("updates").await;

    let (st, initial) = api_req(h.port(), Method::GET, "/api/updates", None).await;
    assert_eq!(st, StatusCode::OK, "{initial}");
    assert_eq!(initial["current"], json!("1.2.0"));
    assert_eq!(initial["currentVersion"], json!("1.2.0"));
    assert_eq!(initial["mode"], json!("notify"));
    assert_eq!(initial["enabled"], json!(true));
    assert_eq!(initial["updateAvailable"], json!(false));
    assert_eq!(initial["source"], json!("source"));
    assert_eq!(initial["canRestart"], json!(false));
    assert_eq!(initial["canRollback"], json!(false));
    assert_eq!(initial.get("error"), Some(&Value::Null));

    fs::write(
        h.data_dir.join("update-check.json"),
        serde_json::to_string(&json!({
            "latest": "1.3.0",
            "checkedAt": "2026-12-07T00:00:00Z",
            "notes": ["Release 1.3.0"]
        }))
        .unwrap(),
    )
    .expect("write update cache");

    let (st, available_res) = api_req(h.port(), Method::GET, "/api/updates", None).await;
    assert_eq!(st, StatusCode::OK, "{available_res}");
    assert_eq!(available_res["latest"], json!("1.3.0"));
    assert_eq!(available_res["updateAvailable"], json!(true));
    assert_eq!(available_res["available"], json!(true));
    assert_eq!(available_res.get("error"), Some(&Value::Null));

    let (st, _) = api_req(
        h.port(),
        Method::PATCH,
        "/api/settings",
        Some(json!({ "updates": { "mode": "off" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, off_res) = api_req(h.port(), Method::GET, "/api/updates?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK, "{off_res}");
    assert_eq!(off_res["mode"], json!("off"));
    assert_eq!(off_res["enabled"], json!(false));
    assert_eq!(off_res["updateAvailable"], json!(false));
    assert!(off_res["latest"].is_null());
    assert_eq!(off_res.get("error"), Some(&Value::Null));

    let (st, _) = api_req(
        h.port(),
        Method::PATCH,
        "/api/settings",
        Some(json!({ "updates": { "mode": "auto" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, refreshed) = api_req(h.port(), Method::GET, "/api/updates?refresh=1", None).await;
    assert_eq!(st, StatusCode::OK, "{refreshed}");
    assert_eq!(refreshed["mode"], json!("auto"));
    assert_eq!(refreshed["enabled"], json!(true));
    assert!(refreshed["checkedAt"].as_str().is_some());
    assert_eq!(refreshed.get("error"), Some(&Value::Null));

    fs::write(
        h.data_dir.join("CHANGELOG.md"),
        "## [1.3.0]\n- Real image engines reader\n- Honest capability gating\n\n## [1.2.0]\n- Initial\n",
    )
    .expect("write changelog");

    let (st, notes) = api_req(
        h.port(),
        Method::GET,
        "/api/updates/notes?version=1.3.0",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{notes}");
    assert_eq!(notes["version"], json!("1.3.0"));
    assert!(
        notes["body"]
            .as_str()
            .is_some_and(|b| b.contains("Real image engines reader")),
        "{notes}"
    );
    assert_eq!(
        notes["notes"],
        json!(["Real image engines reader", "Honest capability gating"])
    );

    let (st, missing_notes) = api_req(
        h.port(),
        Method::GET,
        "/api/updates/notes?version=9.9.9",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{missing_notes}");
    assert_eq!(missing_notes["body"], Value::Null);

    let (st, bad_ver) = api_req(
        h.port(),
        Method::GET,
        "/api/updates/notes?version=../etc",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_ver}");
    assert_eq!(bad_ver["error"]["code"], json!("invalid_version"));

    let (st, install_cap) = api_req(
        h.port(),
        Method::POST,
        "/api/updates/install",
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{install_cap}");
    assert_eq!(
        install_cap["error"]["code"],
        json!("capability_unavailable")
    );
    assert_eq!(install_cap["error"]["capability"], json!("app.self_update"));

    h.shutdown().await;
}
