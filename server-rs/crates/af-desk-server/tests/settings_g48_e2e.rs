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
            enable_ssh_attach: false,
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

    let (st, fresh) = api_req(h.port(), Method::GET, "/api/secrets", None).await;
    assert_eq!(st, StatusCode::OK, "{fresh}");
    assert_eq!(fresh["keys"], json!([]));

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

    let fake_values = [
        "gem-test-key-0001",
        "sk-test-openai-0001",
        "sk-fake-novel-never-echo",
    ];
    let saved_secret_keys = [
        "gemini.apiKey",
        "openai.apiKey",
        "provider.novel-test-9.apiKey",
    ];

    let (st, _) = api_req(
        h.port(),
        Method::PUT,
        "/api/secrets/provider.novel-test-9.apiKey",
        Some(json!({ "value": fake_values[2] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, saved) = api_req(h.port(), Method::GET, "/api/secrets", None).await;
    assert_eq!(st, StatusCode::OK);
    let saved_str = saved.to_string();
    for val in fake_values {
        assert!(!saved_str.contains(val));
    }
    assert_eq!(saved["backend"], "file");
    let saved_secrets = saved["secrets"].as_array().expect("secrets");
    for k in saved_secret_keys {
        assert!(
            saved_secrets
                .iter()
                .any(|item| item["key"] == k && item["configured"] == true),
            "missing {k}: {saved}"
        );
    }
    assert_eq!(
        saved["keys"],
        json!([
            { "key": "openai.apiKey", "set": true },
            { "key": "gemini.apiKey", "set": true }
        ])
    );
    assert_eq!(
        saved["providerKeys"],
        json!([{ "key": "provider.novel-test-9.apiKey", "set": true }])
    );

    for k in saved_secret_keys {
        let (st, _) = api_req(h.port(), Method::DELETE, &format!("/api/secrets/{k}"), None).await;
        assert_eq!(st, StatusCode::OK);
    }

    let (st, cleared) = api_req(h.port(), Method::GET, "/api/secrets", None).await;
    assert_eq!(st, StatusCode::OK);
    let cleared_str = cleared.to_string();
    for val in fake_values {
        assert!(!cleared_str.contains(val));
    }
    assert_eq!(cleared["backend"], "file");
    let cleared_secrets = cleared["secrets"].as_array().expect("secrets");
    for k in saved_secret_keys {
        assert!(!cleared_secrets.iter().any(|item| item["key"] == k));
    }
    assert_eq!(cleared["keys"], json!([]));
    assert_eq!(cleared["providerKeys"], json!([]));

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

    let seeded_cache = serde_json::to_string(&json!({
        "latest": "1.3.0",
        "checkedAt": "2026-12-07T00:00:00Z",
        "notes": ["Release 1.3.0"]
    }))
    .unwrap();
    fs::write(h.data_dir.join("update-check.json"), &seeded_cache).expect("write update cache");

    let (st, unconfigured_cached) = api_req(h.port(), Method::GET, "/api/updates", None).await;
    assert_eq!(st, StatusCode::OK, "{unconfigured_cached}");
    assert_eq!(unconfigured_cached["latest"], json!("1.3.0"));
    assert_eq!(
        unconfigured_cached["checkedAt"],
        json!("2026-12-07T00:00:00Z")
    );
    assert_eq!(unconfigured_cached["updateAvailable"], json!(false));
    assert_eq!(unconfigured_cached["available"], json!(false));
    assert!(
        unconfigured_cached["error"]
            .as_str()
            .is_some_and(|msg| msg.contains("AFDESK_UPDATE_CHECK_URL")),
        "{unconfigured_cached}"
    );
    assert_eq!(
        fs::read_to_string(h.data_dir.join("update-check.json")).expect("read cache"),
        seeded_cache
    );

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
    assert_eq!(refreshed["latest"], json!("1.3.0"));
    assert_eq!(refreshed["checkedAt"], json!("2026-12-07T00:00:00Z"));
    assert_eq!(refreshed["updateAvailable"], json!(false));
    assert_eq!(refreshed["available"], json!(false));
    assert!(
        refreshed["error"]
            .as_str()
            .is_some_and(|msg| msg.contains("AFDESK_UPDATE_CHECK_URL")),
        "{refreshed}"
    );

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

mod updates_boundary_e2e {
    use std::fs;
    use std::io::{BufRead, BufReader};
    use std::os::unix::fs::PermissionsExt;
    use std::path::{Path, PathBuf};
    use std::process::{Child, Stdio};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
    use std::time::{Duration, SystemTime, UNIX_EPOCH};

    use http::{Method, StatusCode};
    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::{TcpListener, TcpStream};
    use tokio::sync::Notify;

    const TOKEN: &str = "updates-boundary-e2e-token-0123456789abc";
    static SEQ: AtomicU64 = AtomicU64::new(1);

    struct ChildServer {
        child: Child,
        port: u16,
        root: PathBuf,
        data_dir: PathBuf,
        cleanup_root: bool,
    }

    impl Drop for ChildServer {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            if self.cleanup_root {
                let _ = fs::remove_dir_all(&self.root);
            }
        }
    }

    fn make_temp_root(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let root = std::env::temp_dir().join(format!(
            "af-upd-e2e-{label}-{}-{}-{nanos}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(&root).expect("mkdir root");
        root
    }

    async fn spawn_real_server_in_root(
        root: PathBuf,
        cleanup_root: bool,
        version: &str,
        feed_url: Option<&str>,
        channel: Option<&str>,
    ) -> ChildServer {
        let bin = PathBuf::from(env!("CARGO_BIN_EXE_af-desk-server"));
        spawn_binary_in_root(&bin, None, root, cleanup_root, version, feed_url, channel).await
    }

    async fn spawn_binary_in_root(
        bin: &Path,
        deployment_root: Option<&Path>,
        root: PathBuf,
        cleanup_root: bool,
        version: &str,
        feed_url: Option<&str>,
        channel: Option<&str>,
    ) -> ChildServer {
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&lock_home).expect("mkdir lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");

        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

        let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env_remove("AFDESK_UPDATE_CHECK")
        .env_remove("CODEDEN_UPDATE_CHECK")
        .env_remove("AFDESK_UPDATE_CHECK_URL")
        .env_remove("AFDESK_UPDATE_CHANNEL")
        .env_remove("AFDESK_SERVER_DEPLOYMENT_ROOT")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--version",
            version,
            "--token-file",
            token_path.to_str().expect("token path"),
            "--lock-home",
            lock_home.to_str().expect("lock path"),
            "--data-dir",
            data_dir.to_str().expect("data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

        if let Some(deployed) = deployment_root {
            cmd.env("AFDESK_SERVER_DEPLOYMENT_ROOT", deployed);
        }
        if let Some(url) = feed_url {
            cmd.env("AFDESK_UPDATE_CHECK_URL", url);
        }
        if let Some(ch) = channel {
            cmd.env("AFDESK_UPDATE_CHANNEL", ch);
        }

        let mut child = cmd.spawn().expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("stdout pipe");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read ready line");
        assert!(n > 0, "server exited before printing ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
        let port = ready["port"].as_u64().expect("ready port") as u16;

        let srv = ChildServer {
            child,
            port,
            root,
            data_dir,
            cleanup_root,
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            if let Ok((st, _)) = api_req_raw(srv.port, Method::GET, "/api/health", None).await
                && st == StatusCode::OK
            {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "server did not become healthy on port {}",
                srv.port
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }

        srv
    }

    async fn spawn_real_server(
        label: &str,
        version: &str,
        feed_url: Option<&str>,
        channel: Option<&str>,
    ) -> ChildServer {
        let root = make_temp_root(label);
        spawn_real_server_in_root(root, true, version, feed_url, channel).await
    }

    async fn api_req_with_token_raw(
        port: u16,
        token: Option<&str>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .map_err(|e| e.to_string())?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("serialize"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if let Some(tok) = token {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let req = builder
            .body(Full::new(bytes::Bytes::from(payload)))
            .map_err(|e| e.to_string())?;
        let resp = sender.send_request(req).await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| e.to_string())?
            .to_bytes();
        Ok((status, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn api_req_raw(
        port: u16,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        api_req_with_token_raw(port, Some(TOKEN), method, path, body).await
    }

    async fn api_req(
        port: u16,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        api_req_raw(port, method, path, body)
            .await
            .expect("api request")
    }

    async fn api_req_token(
        port: u16,
        token: Option<&str>,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        api_req_with_token_raw(port, token, method, path, body)
            .await
            .expect("api request with token")
    }

    async fn pair_mobile_token(port: u16, scope: &str, device_name: &str) -> String {
        let (st, issued) = api_req(
            port,
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "allowLoopback": true, "scope": scope })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "issue pair ({scope}): {issued}");
        let code = issued["code"].as_str().expect("pair code").to_string();
        let env_id = issued["environmentId"]
            .as_str()
            .expect("environmentId")
            .to_string();
        let (st, exchanged) = api_req_token(
            port,
            None,
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": code,
                "deviceName": device_name,
                "platform": "android",
                "env": env_id,
                "scope": scope,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "exchange pair ({scope}): {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    fn read_disk_cache(data_dir: &Path) -> Value {
        let raw = fs::read_to_string(data_dir.join("update-check.json")).expect("read cache");
        serde_json::from_str(&raw).expect("parse cache")
    }

    #[tokio::test]
    async fn updates_unconfigured_feed_does_not_claim_latest_or_available() {
        let srv = spawn_real_server("unconfigured", "0.7.14", None, None).await;

        let (st, initial) = api_req(srv.port, Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{initial}");
        assert_eq!(initial["current"], json!("0.7.14"));
        assert_eq!(initial["latest"], Value::Null);
        assert_eq!(initial["checkedAt"], Value::Null);
        assert_eq!(initial["updateAvailable"], json!(false));
        assert_eq!(initial["available"], json!(false));
        assert_eq!(initial["error"], Value::Null);
        assert_eq!(initial["checkConfigured"], json!(false));

        let (st, refreshed) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{refreshed}");
        assert_eq!(refreshed["latest"], Value::Null);
        assert_eq!(refreshed["checkedAt"], Value::Null);
        assert_eq!(refreshed["updateAvailable"], json!(false));
        assert_eq!(refreshed["available"], json!(false));
        assert_eq!(refreshed["checkConfigured"], json!(false));
        assert!(
            refreshed["error"]
                .as_str()
                .is_some_and(|msg| msg.contains("AFDESK_UPDATE_CHECK_URL")),
            "{refreshed}"
        );
    }

    const NEW_RELEASE: &str = "0.7.14-aaaaaaaa";
    const OLD_RELEASE: &str = "0.7.13-bbbbbbbb";

    fn deployment_record(changes: Value) -> Value {
        let mut record = json!({
            "schema": 1,
            "deployId": "20261223T010203Z-abcdef",
            "kind": "deploy",
            "startedFrom": "settled",
            "phase": "settled",
            "result": "confirmed",
            "reason": null,
            "verified": true,
            "target": NEW_RELEASE,
            "fallback": {
                "release": OLD_RELEASE,
                "fingerprint": "f".repeat(64),
                "backup": { "file": "20261223T010203Z-abcdef.db", "sha256": "e".repeat(64) },
            },
            "dataVolumeSerial": "vol-secret-serial",
            "startedAt": "2026-12-23T01:02:03Z",
            "updatedAt": "2026-12-23T01:04:05Z",
        });
        for (key, value) in changes.as_object().expect("changes") {
            record[key] = value.clone();
        }
        record
    }

    fn select_release(deployed: &Path, release: &str) {
        let current = deployed.join("opt/afdesk/current");
        let _ = fs::remove_file(&current);
        std::os::unix::fs::symlink(deployed.join("opt/afdesk/releases").join(release), &current)
            .expect("select release");
    }

    fn unknown_deployment(current_release: Value) -> Value {
        json!({
            "state": "unknown",
            "kind": null,
            "currentRelease": current_release,
            "previousRelease": null,
            "targetRelease": null,
            "reason": null,
            "verified": false,
            "finishedAt": null,
        })
    }

    #[tokio::test]
    async fn server_deployment_reports_the_record_only_when_it_matches_the_running_release() {
        let path = "/api/updates/deployment";
        let root = make_temp_root("deployment");
        let deployed = root.join("deployed");
        let record_path = deployed.join("var/lib/afdesk/deploy/record.json");
        fs::create_dir_all(record_path.parent().expect("record folder")).expect("mkdir record");
        for release in [NEW_RELEASE, OLD_RELEASE] {
            fs::create_dir_all(deployed.join("opt/afdesk/releases").join(release))
                .expect("mkdir release");
        }
        let bin = deployed
            .join("opt/afdesk/releases")
            .join(NEW_RELEASE)
            .join("af-desk-server");
        fs::copy(env!("CARGO_BIN_EXE_af-desk-server"), &bin).expect("install release");
        select_release(&deployed, NEW_RELEASE);

        let srv = spawn_binary_in_root(
            &bin,
            Some(&deployed),
            root.join("server"),
            false,
            "0.7.14",
            None,
            None,
        )
        .await;
        let (st, missing) = api_req(srv.port, Method::GET, path, None).await;
        assert_eq!(st, StatusCode::OK, "{missing}");
        assert_eq!(missing, unknown_deployment(json!(NEW_RELEASE)));

        let host_path = deployed.display().to_string();
        for (label, raw) in [
            ("broken", "{ \"schema\": 1".to_string()),
            (
                "oversized",
                format!("{}{}", deployment_record(json!({})), " ".repeat(70_000)),
            ),
            (
                "schema",
                deployment_record(json!({ "schema": 2 })).to_string(),
            ),
            (
                "phase",
                deployment_record(json!({ "phase": "later" })).to_string(),
            ),
            (
                "no result",
                deployment_record(json!({ "result": null })).to_string(),
            ),
            (
                "reason path",
                deployment_record(json!({ "reason": host_path })).to_string(),
            ),
            (
                "target path",
                deployment_record(json!({ "target": host_path })).to_string(),
            ),
            (
                "other target",
                deployment_record(json!({ "target": OLD_RELEASE })).to_string(),
            ),
            (
                "confirmed without a check",
                deployment_record(json!({ "verified": false })).to_string(),
            ),
            (
                "confirmed rollback",
                deployment_record(json!({ "kind": "rollback" })).to_string(),
            ),
            (
                "returned to another release",
                deployment_record(json!({ "result": "rolled_back" })).to_string(),
            ),
            (
                "returned to nothing",
                deployment_record(json!({ "result": "rolled_back", "fallback": null })).to_string(),
            ),
        ] {
            fs::write(&record_path, raw).expect("write record");
            let (st, body) = api_req(srv.port, Method::GET, path, None).await;
            assert_eq!(st, StatusCode::OK, "{label}: {body}");
            assert_eq!(body, unknown_deployment(json!(NEW_RELEASE)), "{label}");
        }

        let ended = json!("2026-12-23T01:04:05Z");
        for (changes, expected) in [
            (
                json!({}),
                json!({ "state": "confirmed", "kind": "deploy", "previousRelease": OLD_RELEASE,
                    "targetRelease": NEW_RELEASE, "reason": null, "verified": true, "finishedAt": ended }),
            ),
            (
                json!({ "result": "rolled_back", "reason": "not_confirmed", "verified": false,
                    "target": OLD_RELEASE, "fallback": { "release": NEW_RELEASE } }),
                json!({ "state": "rolled_back", "kind": "deploy", "previousRelease": null,
                    "targetRelease": OLD_RELEASE, "reason": "not_confirmed", "verified": false,
                    "finishedAt": ended }),
            ),
            (
                json!({ "kind": "rollback", "result": "rolled_back",
                    "fallback": { "release": NEW_RELEASE } }),
                json!({ "state": "rolled_back", "kind": "rollback", "previousRelease": null,
                    "targetRelease": NEW_RELEASE, "reason": null, "verified": true, "finishedAt": ended }),
            ),
            (
                json!({ "result": "cancelled", "reason": "active_runs", "target": OLD_RELEASE,
                    "fallback": null }),
                json!({ "state": "cancelled", "kind": "deploy", "previousRelease": null,
                    "targetRelease": OLD_RELEASE, "reason": "active_runs", "verified": true,
                    "finishedAt": ended }),
            ),
            (
                json!({ "phase": "halted", "result": null, "reason": "migration_present",
                    "verified": false }),
                json!({ "state": "needs_human", "kind": "deploy", "previousRelease": OLD_RELEASE,
                    "targetRelease": NEW_RELEASE, "reason": "migration_present", "verified": false,
                    "finishedAt": ended }),
            ),
            (
                json!({ "phase": "starting", "result": null, "verified": false }),
                json!({ "state": "in_progress", "kind": "deploy", "previousRelease": OLD_RELEASE,
                    "targetRelease": NEW_RELEASE, "reason": null, "verified": false,
                    "finishedAt": null }),
            ),
        ] {
            fs::write(&record_path, deployment_record(changes).to_string()).expect("write record");
            let (st, body) = api_req(srv.port, Method::GET, path, None).await;
            assert_eq!(st, StatusCode::OK, "{body}");
            let mut expected = expected;
            expected["currentRelease"] = json!(NEW_RELEASE);
            assert_eq!(body, expected);
        }

        select_release(&deployed, OLD_RELEASE);
        let (_, during) = api_req(srv.port, Method::GET, path, None).await;
        assert_eq!(during["state"], "in_progress", "{during}");
        fs::write(&record_path, deployment_record(json!({})).to_string()).expect("write record");
        let (_, moved) = api_req(srv.port, Method::GET, path, None).await;
        assert_eq!(moved, unknown_deployment(json!(NEW_RELEASE)));
        select_release(&deployed, NEW_RELEASE);

        for scope in ["mobile:standard", "mobile:readonly"] {
            let token = pair_mobile_token(srv.port, scope, "deployment-phone").await;
            let (st, denied) = api_req_token(srv.port, Some(&token), Method::GET, path, None).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{scope}: {denied}");
            assert_eq!(denied["error"]["code"], "forbidden", "{scope}");
            let (st, updates) =
                api_req_token(srv.port, Some(&token), Method::GET, "/api/updates", None).await;
            assert_eq!(st, StatusCode::OK, "{scope}: {updates}");
        }
        let (_, updates) = api_req(srv.port, Method::GET, "/api/updates", None).await;
        let update_keys = |body: &Value| -> Vec<String> {
            body.as_object()
                .map(|fields| fields.keys().cloned().collect())
                .unwrap_or_default()
        };
        let keys_when_on = update_keys(&updates);
        assert_eq!(updates["canRollback"], json!(false));
        let (st, install) = api_req(
            srv.port,
            Method::POST,
            "/api/updates/install",
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{install}");
        drop(srv);

        let elsewhere = spawn_binary_in_root(
            Path::new(env!("CARGO_BIN_EXE_af-desk-server")),
            Some(&deployed),
            root.join("elsewhere"),
            false,
            "0.7.14",
            None,
            None,
        )
        .await;
        let (_, body) = api_req(elsewhere.port, Method::GET, path, None).await;
        assert_eq!(body, unknown_deployment(Value::Null));
        drop(elsewhere);

        let off = spawn_real_server_in_root(root.join("off"), false, "0.7.14", None, None).await;
        let (st, body) = api_req(off.port, Method::GET, path, None).await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{body}");
        assert_eq!(body["error"]["code"], "capability_unavailable");
        assert_eq!(body["error"]["capability"], "updates.server_deployment");
        let (_, updates) = api_req(off.port, Method::GET, "/api/updates", None).await;
        assert!(!keys_when_on.is_empty());
        assert_eq!(keys_when_on, update_keys(&updates));
        drop(off);
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn updates_fail_closed_for_unknown_current_version_and_preserve_capabilities() {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = r#"{"version":"0.7.15","channel":"stable","notes":["New build"]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let feed_url = format!("http://127.0.0.1:{feed_port}/latest.json");
        let srv =
            spawn_real_server("unknown-ver", "unknown", Some(&feed_url), Some("stable")).await;

        let (st, body) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        assert_eq!(body["current"], json!("unknown"));
        assert_eq!(body["latest"], json!("0.7.15"));
        assert_eq!(body["error"], Value::Null);
        assert_eq!(body["updateAvailable"], json!(false));
        assert_eq!(body["available"], json!(false));

        for path in [
            "/api/updates/install",
            "/api/updates/restart",
            "/api/updates/rollback",
        ] {
            let (st, cap) = api_req(srv.port, Method::POST, path, Some(json!({}))).await;
            assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{path}: {cap}");
            assert_eq!(cap["error"]["code"], json!("capability_unavailable"));
            assert_eq!(cap["error"]["capability"], json!("app.self_update"));
        }

        feed_task.abort();
    }

    #[tokio::test]
    async fn updates_separate_last_success_from_errors_reject_mismatch_and_drop_late_responses() {
        let mode = Arc::new(AtomicUsize::new(0));
        let race_calls = Arc::new(AtomicUsize::new(0));
        let slow_started = Arc::new(Notify::new());
        let slow_release = Arc::new(Notify::new());

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let mode_srv = Arc::clone(&mode);
        let race_calls_srv = Arc::clone(&race_calls);
        let started_srv = Arc::clone(&slow_started);
        let release_srv = Arc::clone(&slow_release);

        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mode_conn = Arc::clone(&mode_srv);
                let race_conn = Arc::clone(&race_calls_srv);
                let started_conn = Arc::clone(&started_srv);
                let release_conn = Arc::clone(&release_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let current_mode = mode_conn.load(Ordering::SeqCst);
                    let (status, body) = match current_mode {
                        0 => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.15","notes":["Stable 0.7.15"]}"#,
                        ),
                        1 => ("503 Service Unavailable", r#"{"error":"offline"}"#),
                        2 => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"canary","version":"0.7.16","notes":["Canary"]}"#,
                        ),
                        3 => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"stable","available":false,"version":"0.7.16","notes":["Staged"]}"#,
                        ),
                        4 => {
                            let call_idx = race_conn.fetch_add(1, Ordering::SeqCst);
                            if call_idx == 0 {
                                started_conn.notify_one();
                                release_conn.notified().await;
                                (
                                    "200 OK",
                                    r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.13","notes":["Late older"]}"#,
                                )
                            } else {
                                (
                                    "200 OK",
                                    r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.16","notes":["Fresh 0.7.16"]}"#,
                                )
                            }
                        }
                        _ => ("500 Internal Server Error", "{}"),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let feed_url = format!("http://127.0.0.1:{feed_port}/feed.json");
        let srv = spawn_real_server("boundaries", "0.7.14", Some(&feed_url), Some("stable")).await;

        let (st, ok_res) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{ok_res}");
        assert_eq!(ok_res["latest"], json!("0.7.15"));
        assert_eq!(ok_res["updateAvailable"], json!(true));
        assert_eq!(ok_res["available"], json!(true));
        assert_eq!(ok_res["error"], Value::Null);
        let first_checked_at = ok_res["checkedAt"]
            .as_str()
            .expect("checkedAt string")
            .to_string();

        mode.store(1, Ordering::SeqCst);
        let (st, err_res) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{err_res}");
        assert_eq!(err_res["latest"], json!("0.7.15"));
        assert_eq!(err_res["checkedAt"], json!(first_checked_at));
        assert_eq!(err_res["updateAvailable"], json!(false));
        assert_eq!(err_res["available"], json!(false));
        assert!(
            err_res["error"]
                .as_str()
                .is_some_and(|e| e.contains("HTTP 503")),
            "{err_res}"
        );
        let disk_after_err = read_disk_cache(&srv.data_dir);
        assert_eq!(disk_after_err["lastSuccessAt"], json!(first_checked_at));
        assert!(disk_after_err["lastErrorAt"].as_str().is_some());

        mode.store(2, Ordering::SeqCst);
        let (st, ch_res) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{ch_res}");
        assert_eq!(ch_res["latest"], json!("0.7.15"));
        assert_eq!(ch_res["checkedAt"], json!(first_checked_at));
        assert_eq!(ch_res["updateAvailable"], json!(false));
        assert!(
            ch_res["error"].as_str().is_some_and(|e| e.contains("채널")),
            "{ch_res}"
        );

        mode.store(3, Ordering::SeqCst);
        let (st, rollout_res) =
            api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{rollout_res}");
        assert_eq!(rollout_res["latest"], json!("0.7.15"));
        assert_eq!(rollout_res["checkedAt"], json!(first_checked_at));
        assert_eq!(rollout_res["updateAvailable"], json!(false));
        assert!(
            rollout_res["error"]
                .as_str()
                .is_some_and(|e| e.contains("아직 배포되지 않았습니다")),
            "{rollout_res}"
        );

        mode.store(4, Ordering::SeqCst);
        let port_slow = srv.port;
        let slow_task = tokio::spawn(async move {
            api_req(port_slow, Method::GET, "/api/updates?refresh=1", None).await
        });
        slow_started.notified().await;

        let (st, fast_res) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{fast_res}");
        assert_eq!(fast_res["latest"], json!("0.7.16"));
        assert_eq!(fast_res["error"], Value::Null);
        assert_eq!(fast_res["updateAvailable"], json!(true));

        slow_release.notify_one();
        let (st_slow, slow_res) = slow_task.await.expect("slow join");
        assert_eq!(st_slow, StatusCode::OK, "{slow_res}");
        assert_eq!(slow_res["latest"], json!("0.7.16"));
        assert_eq!(slow_res["error"], Value::Null);
        assert_eq!(slow_res["updateAvailable"], json!(true));

        let (st, final_res) = api_req(srv.port, Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{final_res}");
        assert_eq!(final_res["latest"], json!("0.7.16"));
        assert_eq!(final_res["error"], Value::Null);
        assert_eq!(final_res["updateAvailable"], json!(true));

        let (st, notes_res) = api_req(
            srv.port,
            Method::GET,
            "/api/updates/notes?version=0.7.16",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{notes_res}");
        assert_eq!(notes_res["notes"], json!(["Fresh 0.7.16"]));

        let (st, bad_notes) = api_req(
            srv.port,
            Method::GET,
            "/api/updates/notes?version=../etc",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_notes}");
        assert_eq!(bad_notes["error"]["code"], json!("invalid_version"));

        feed_task.abort();
    }

    #[tokio::test]
    async fn updates_mobile_readonly_allows_cache_read_and_forbids_explicit_refresh() {
        let feed_hits = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let hits_srv = Arc::clone(&feed_hits);
        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let hits_conn = Arc::clone(&hits_srv);
                tokio::spawn(async move {
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.15","notes":["Cached note"]}"#;
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let feed_url = format!("http://127.0.0.1:{feed_port}/latest.json");
        let srv = spawn_real_server("ro-refresh", "0.7.14", Some(&feed_url), Some("stable")).await;

        let (st, owner_ok) = api_req(srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{owner_ok}");
        assert_eq!(owner_ok["latest"], json!("0.7.15"));
        assert_eq!(feed_hits.load(Ordering::SeqCst), 1);

        let ro_token = pair_mobile_token(srv.port, "mobile:readonly", "Pixel-RO").await;

        let (st, ro_read) =
            api_req_token(srv.port, Some(&ro_token), Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{ro_read}");
        assert_eq!(ro_read["latest"], json!("0.7.15"));
        assert_eq!(ro_read["updateAvailable"], json!(true));
        assert_eq!(feed_hits.load(Ordering::SeqCst), 1);

        for refresh_path in ["/api/updates?refresh=1", "/api/updates?refresh=true"] {
            let (st, denied) =
                api_req_token(srv.port, Some(&ro_token), Method::GET, refresh_path, None).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{refresh_path}: {denied}");
            assert_eq!(denied["error"]["code"], json!("forbidden"));
        }
        assert_eq!(feed_hits.load(Ordering::SeqCst), 1);

        let (st, ro_notes) = api_req_token(
            srv.port,
            Some(&ro_token),
            Method::GET,
            "/api/updates/notes?version=0.7.15",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{ro_notes}");
        assert_eq!(ro_notes["notes"], json!(["Cached note"]));

        let (st, ro_install) = api_req_token(
            srv.port,
            Some(&ro_token),
            Method::POST,
            "/api/updates/install",
            Some(json!({})),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{ro_install}");

        let std_token = pair_mobile_token(srv.port, "mobile:standard", "Pixel-STD").await;
        let (st, std_refresh) = api_req_token(
            srv.port,
            Some(&std_token),
            Method::GET,
            "/api/updates?refresh=1",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{std_refresh}");
        assert_eq!(feed_hits.load(Ordering::SeqCst), 2);

        feed_task.abort();
    }

    #[tokio::test]
    async fn updates_channel_switch_suppresses_cached_other_channel_release() {
        let mode = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let mode_srv = Arc::clone(&mode);
        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mode_conn = Arc::clone(&mode_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let body = match mode_conn.load(Ordering::SeqCst) {
                        0 => {
                            r#"{"product":"agentflow-desk","channel":"canary","version":"0.8.0-canary.1","notes":["Canary build"]}"#
                        }
                        _ => {
                            r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.15","notes":["Stable 0.7.15"]}"#
                        }
                    };
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let feed_url = format!("http://127.0.0.1:{feed_port}/feed.json");
        let shared_root = make_temp_root("channel-switch");

        {
            let canary_srv = spawn_real_server_in_root(
                shared_root.clone(),
                false,
                "0.7.14",
                Some(&feed_url),
                Some("canary"),
            )
            .await;

            let (st, canary_res) =
                api_req(canary_srv.port, Method::GET, "/api/updates?refresh=1", None).await;
            assert_eq!(st, StatusCode::OK, "{canary_res}");
            assert_eq!(canary_res["latest"], json!("0.8.0-canary.1"));
            assert_eq!(canary_res["updateAvailable"], json!(true));
            assert_eq!(canary_res["available"], json!(true));
            let disk = read_disk_cache(&canary_srv.data_dir);
            assert_eq!(disk["channel"], json!("canary"));
        }

        mode.store(1, Ordering::SeqCst);
        let stable_srv =
            spawn_real_server_in_root(shared_root, true, "0.7.14", Some(&feed_url), Some("stable"))
                .await;

        let (st, stable_cached) = api_req(stable_srv.port, Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{stable_cached}");
        assert_eq!(stable_cached["updateAvailable"], json!(false));
        assert_eq!(stable_cached["available"], json!(false));
        assert_eq!(stable_cached["latest"], Value::Null);
        assert_eq!(stable_cached["checkedAt"], Value::Null);
        assert_eq!(stable_cached["error"], Value::Null);

        let (st, canary_notes) = api_req(
            stable_srv.port,
            Method::GET,
            "/api/updates/notes?version=0.8.0-canary.1",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{canary_notes}");
        assert_eq!(canary_notes["notes"], json!([]));

        let (st, stable_refreshed) =
            api_req(stable_srv.port, Method::GET, "/api/updates?refresh=1", None).await;
        assert_eq!(st, StatusCode::OK, "{stable_refreshed}");
        assert_eq!(stable_refreshed["latest"], json!("0.7.15"));
        assert_eq!(stable_refreshed["updateAvailable"], json!(true));
        assert_eq!(stable_refreshed["available"], json!(true));
        assert_eq!(stable_refreshed["error"], Value::Null);
        let disk_stable = read_disk_cache(&stable_srv.data_dir);
        assert_eq!(disk_stable["channel"], json!("stable"));

        feed_task.abort();
    }

    #[tokio::test]
    async fn updates_cross_channel_errors_do_not_leak_or_contaminate_cache() {
        let mode = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let mode_srv = Arc::clone(&mode);
        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let mode_conn = Arc::clone(&mode_srv);
                tokio::spawn(async move {
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let (status, body) = match mode_conn.load(Ordering::SeqCst) {
                        0 => ("503 Service Unavailable", r#"{"error":"canary down"}"#),
                        1 => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"canary","version":"0.8.0-canary.1","notes":["Canary"]}"#,
                        ),
                        2 => ("503 Service Unavailable", r#"{"error":"stable down"}"#),
                        _ => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.15","notes":["Stable"]}"#,
                        ),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let feed_url = format!("http://127.0.0.1:{feed_port}/feed.json");
        let shared_root = make_temp_root("cross-channel-err");

        {
            mode.store(0, Ordering::SeqCst);
            let canary_err_srv = spawn_real_server_in_root(
                shared_root.clone(),
                false,
                "0.7.14",
                Some(&feed_url),
                Some("canary"),
            )
            .await;
            let (st, res) = api_req(
                canary_err_srv.port,
                Method::GET,
                "/api/updates?refresh=1",
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{res}");
            assert!(
                res["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("HTTP 503")),
                "{res}"
            );
            let disk = read_disk_cache(&canary_err_srv.data_dir);
            assert_eq!(disk["channel"], json!("canary"));
        }

        {
            let stable_plain_srv = spawn_real_server_in_root(
                shared_root.clone(),
                false,
                "0.7.14",
                Some(&feed_url),
                Some("stable"),
            )
            .await;
            let (st, res) = api_req(stable_plain_srv.port, Method::GET, "/api/updates", None).await;
            assert_eq!(st, StatusCode::OK, "{res}");
            assert_eq!(res["latest"], Value::Null);
            assert_eq!(res["checkedAt"], Value::Null);
            assert_eq!(res["error"], Value::Null);
            assert_eq!(res["updateAvailable"], json!(false));
            assert_eq!(res["available"], json!(false));
        }

        {
            mode.store(1, Ordering::SeqCst);
            let canary_ok_srv = spawn_real_server_in_root(
                shared_root.clone(),
                false,
                "0.7.14",
                Some(&feed_url),
                Some("canary"),
            )
            .await;
            let (st, res) = api_req(
                canary_ok_srv.port,
                Method::GET,
                "/api/updates?refresh=1",
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{res}");
            assert_eq!(res["latest"], json!("0.8.0-canary.1"));
            assert_eq!(res["updateAvailable"], json!(true));
        }

        {
            mode.store(2, Ordering::SeqCst);
            let stable_fail_srv = spawn_real_server_in_root(
                shared_root.clone(),
                false,
                "0.7.14",
                Some(&feed_url),
                Some("stable"),
            )
            .await;
            let (st, res) = api_req(
                stable_fail_srv.port,
                Method::GET,
                "/api/updates?refresh=1",
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{res}");
            assert_eq!(res["latest"], Value::Null);
            assert_eq!(res["checkedAt"], Value::Null);
            assert_eq!(res["updateAvailable"], json!(false));
            assert_eq!(res["available"], json!(false));
            assert!(
                res["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("HTTP 503")),
                "{res}"
            );
            let disk = read_disk_cache(&stable_fail_srv.data_dir);
            assert_eq!(disk["channel"], json!("stable"));
            assert_eq!(disk["latest"], Value::Null);
            assert_eq!(disk["checkedAt"], Value::Null);

            mode.store(3, Ordering::SeqCst);
            let (st, ok_res) = api_req(
                stable_fail_srv.port,
                Method::GET,
                "/api/updates?refresh=1",
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "{ok_res}");
            assert_eq!(ok_res["latest"], json!("0.7.15"));
            assert_eq!(ok_res["updateAvailable"], json!(true));
            assert_eq!(ok_res["error"], Value::Null);
        }

        {
            let canary_plain_srv = spawn_real_server_in_root(
                shared_root,
                true,
                "0.7.14",
                Some(&feed_url),
                Some("canary"),
            )
            .await;
            let (st, res) = api_req(canary_plain_srv.port, Method::GET, "/api/updates", None).await;
            assert_eq!(st, StatusCode::OK, "{res}");
            assert_eq!(res["latest"], Value::Null);
            assert_eq!(res["checkedAt"], Value::Null);
            assert_eq!(res["error"], Value::Null);
            assert_eq!(res["updateAvailable"], json!(false));
            assert_eq!(res["available"], json!(false));
        }

        feed_task.abort();
    }

    #[tokio::test]
    async fn updates_plain_get_and_readonly_suppress_stale_cache_without_feed_url_and_preserve_checked_at()
     {
        let feed_hits = Arc::new(AtomicUsize::new(0));
        let feed_mode = Arc::new(AtomicUsize::new(0));
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let feed_port = listener.local_addr().expect("addr").port();
        let hits_srv = Arc::clone(&feed_hits);
        let mode_srv = Arc::clone(&feed_mode);
        let feed_task = tokio::spawn(async move {
            loop {
                let Ok((mut sock, _)) = listener.accept().await else {
                    break;
                };
                let hits_conn = Arc::clone(&hits_srv);
                let mode_conn = Arc::clone(&mode_srv);
                tokio::spawn(async move {
                    hits_conn.fetch_add(1, Ordering::SeqCst);
                    let mut buf = [0u8; 1024];
                    let _ = sock.read(&mut buf).await;
                    let (status, body) = match mode_conn.load(Ordering::SeqCst) {
                        0 => ("503 Service Unavailable", r#"{"error":"upstream down"}"#),
                        _ => (
                            "200 OK",
                            r#"{"product":"agentflow-desk","channel":"stable","version":"0.7.16","notes":["Recovered 0.7.16"]}"#,
                        ),
                    };
                    let resp = format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        body.len(),
                        body
                    );
                    let _ = sock.write_all(resp.as_bytes()).await;
                });
            }
        });

        let seeded_raw = serde_json::to_string(&json!({
            "latest": "0.7.15",
            "channel": "stable",
            "checkedAt": "2026-12-07T00:00:00Z",
            "lastSuccessAt": "2026-12-07T00:00:00Z",
            "notes": ["Cached 0.7.15"]
        }))
        .unwrap();

        for (label, feed_opt) in [("unset-feed", None), ("blank-feed", Some("   "))] {
            let root = make_temp_root(label);
            let srv =
                spawn_real_server_in_root(root, true, "0.7.14", feed_opt, Some("stable")).await;
            let cache_path = srv.data_dir.join("update-check.json");
            fs::write(&cache_path, &seeded_raw).expect("seed stale cache");
            let ro_token = pair_mobile_token(srv.port, "mobile:readonly", "Pixel-RO-Unset").await;

            let (st, owner_get) = api_req(srv.port, Method::GET, "/api/updates", None).await;
            assert_eq!(st, StatusCode::OK, "{label}: {owner_get}");
            assert_eq!(owner_get["latest"], json!("0.7.15"));
            assert_eq!(owner_get["checkedAt"], json!("2026-12-07T00:00:00Z"));
            assert_eq!(owner_get["updateAvailable"], json!(false));
            assert_eq!(owner_get["available"], json!(false));
            assert_eq!(owner_get["checkConfigured"], json!(false));
            assert!(
                owner_get["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("AFDESK_UPDATE_CHECK_URL")),
                "{label}: {owner_get}"
            );
            assert_eq!(fs::read_to_string(&cache_path).expect("disk"), seeded_raw);

            let (st, ro_get) =
                api_req_token(srv.port, Some(&ro_token), Method::GET, "/api/updates", None).await;
            assert_eq!(st, StatusCode::OK, "{label}: {ro_get}");
            assert_eq!(ro_get["latest"], json!("0.7.15"));
            assert_eq!(ro_get["checkedAt"], json!("2026-12-07T00:00:00Z"));
            assert_eq!(ro_get["updateAvailable"], json!(false));
            assert_eq!(ro_get["available"], json!(false));
            assert_eq!(ro_get["checkConfigured"], json!(false));
            assert!(
                ro_get["error"]
                    .as_str()
                    .is_some_and(|e| e.contains("AFDESK_UPDATE_CHECK_URL")),
                "{label}: {ro_get}"
            );
            assert_eq!(fs::read_to_string(&cache_path).expect("disk"), seeded_raw);

            let (st, ro_refresh) = api_req_token(
                srv.port,
                Some(&ro_token),
                Method::GET,
                "/api/updates?refresh=1",
                None,
            )
            .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{label}: {ro_refresh}");
            assert_eq!(ro_refresh["error"]["code"], json!("forbidden"));
            assert_eq!(fs::read_to_string(&cache_path).expect("disk"), seeded_raw);
        }
        assert_eq!(feed_hits.load(Ordering::SeqCst), 0);

        let canary_root = make_temp_root("unset-feed-channel-iso");
        let canary_srv =
            spawn_real_server_in_root(canary_root, true, "0.7.14", None, Some("canary")).await;
        let canary_cache = canary_srv.data_dir.join("update-check.json");
        fs::write(&canary_cache, &seeded_raw).expect("seed stable cache on canary");
        let (st, canary_get) = api_req(canary_srv.port, Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{canary_get}");
        assert_eq!(canary_get["latest"], Value::Null);
        assert_eq!(canary_get["checkedAt"], Value::Null);
        assert_eq!(canary_get["error"], Value::Null);
        assert_eq!(canary_get["updateAvailable"], json!(false));
        assert_eq!(canary_get["available"], json!(false));
        assert_eq!(fs::read_to_string(&canary_cache).expect("disk"), seeded_raw);

        let feed_url = format!("http://127.0.0.1:{feed_port}/feed.json");
        let configured_root = make_temp_root("configured-feed-positive");
        let configured_srv = spawn_real_server_in_root(
            configured_root,
            true,
            "0.7.14",
            Some(&feed_url),
            Some("stable"),
        )
        .await;
        let configured_cache = configured_srv.data_dir.join("update-check.json");
        fs::write(&configured_cache, &seeded_raw).expect("seed configured cache");
        let ro_cfg =
            pair_mobile_token(configured_srv.port, "mobile:readonly", "Pixel-RO-Cfg").await;

        let (st, pos_owner) = api_req(configured_srv.port, Method::GET, "/api/updates", None).await;
        assert_eq!(st, StatusCode::OK, "{pos_owner}");
        assert_eq!(pos_owner["latest"], json!("0.7.15"));
        assert_eq!(pos_owner["checkedAt"], json!("2026-12-07T00:00:00Z"));
        assert_eq!(pos_owner["updateAvailable"], json!(true));
        assert_eq!(pos_owner["available"], json!(true));
        assert_eq!(pos_owner["error"], Value::Null);
        assert_eq!(pos_owner["checkConfigured"], json!(true));
        assert_eq!(feed_hits.load(Ordering::SeqCst), 0);
        assert_eq!(
            fs::read_to_string(&configured_cache).expect("disk"),
            seeded_raw
        );

        let (st, pos_ro) = api_req_token(
            configured_srv.port,
            Some(&ro_cfg),
            Method::GET,
            "/api/updates",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{pos_ro}");
        assert_eq!(pos_ro["updateAvailable"], json!(true));
        assert_eq!(pos_ro["available"], json!(true));
        assert_eq!(pos_ro["checkedAt"], json!("2026-12-07T00:00:00Z"));
        assert_eq!(pos_ro["checkConfigured"], json!(true));
        assert_eq!(feed_hits.load(Ordering::SeqCst), 0);

        let (st, ro_cfg_refresh) = api_req_token(
            configured_srv.port,
            Some(&ro_cfg),
            Method::GET,
            "/api/updates?refresh=1",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{ro_cfg_refresh}");
        assert_eq!(feed_hits.load(Ordering::SeqCst), 0);

        let (st, err_refresh) = api_req(
            configured_srv.port,
            Method::GET,
            "/api/updates?refresh=1",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{err_refresh}");
        assert_eq!(feed_hits.load(Ordering::SeqCst), 1);
        assert_eq!(err_refresh["checkedAt"], json!("2026-12-07T00:00:00Z"));
        assert_eq!(err_refresh["updateAvailable"], json!(false));
        assert_eq!(err_refresh["available"], json!(false));
        assert_eq!(err_refresh["checkConfigured"], json!(true));
        assert!(
            err_refresh["error"]
                .as_str()
                .is_some_and(|e| e.contains("HTTP 503")),
            "{err_refresh}"
        );

        feed_mode.store(1, Ordering::SeqCst);
        let (st, rec_refresh) = api_req(
            configured_srv.port,
            Method::GET,
            "/api/updates?refresh=1",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{rec_refresh}");
        assert_eq!(feed_hits.load(Ordering::SeqCst), 2);
        assert_eq!(rec_refresh["latest"], json!("0.7.16"));
        assert_eq!(rec_refresh["updateAvailable"], json!(true));
        assert_eq!(rec_refresh["available"], json!(true));
        assert_eq!(rec_refresh["error"], Value::Null);
        assert_ne!(rec_refresh["checkedAt"], json!("2026-12-07T00:00:00Z"));

        feed_task.abort();
    }
}
