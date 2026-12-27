#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "turn-stop-reason-e2e-token-0123456789abcdef";

struct StopReasonFx {
    root: PathBuf,
    data_dir: PathBuf,
    lock_home: PathBuf,
    repo_dir: PathBuf,
    home_dir: PathBuf,
    bin_dir: PathBuf,
    cli_path: PathBuf,
    pid_file: PathBuf,
    server: Option<RunningServer>,
}

impl StopReasonFx {
    async fn start() -> Self {
        let root =
            std::env::temp_dir().join(format!("af-turn-stop-reason-e2e-{}", uuid::Uuid::new_v4()));
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        let repo_dir = root.join("repo");
        let home_dir = root.join("home");
        let bin_dir = root.join("bin");
        for dir in [&data_dir, &lock_home, &repo_dir, &home_dir, &bin_dir] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
        fs::write(repo_dir.join("README.md"), "# Turn Stop Reason E2E\n").expect("write readme");
        let pid_file = root.join("provider.pid");
        let cli_path = root.join("fake-provider.sh");
        write_slow_provider(&cli_path, &pid_file);

        let mut fx = Self {
            root,
            data_dir,
            lock_home,
            repo_dir,
            home_dir,
            bin_dir,
            cli_path,
            pid_file,
            server: None,
        };
        fx.spawn_server().await;
        fx
    }

    async fn spawn_server(&mut self) {
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.lock_home.clone(),
            data_dir: Some(self.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "turn-stop-reason-e2e".to_string(),
            instance_id: "turn-stop-reason-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server = spawn_server_with_isolated_discovery(
            cfg,
            self.home_dir.clone(),
            self.bin_dir.clone(),
            true,
        )
        .await
        .expect("spawn server");
        server.set_test_provider_bin(Some(self.cli_path.clone()));
        self.server = Some(server);
    }

    async fn stop_server(&mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(
            &self.data_dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    async fn req(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.as_ref().expect("server running").port();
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
            .map(|v| serde_json::to_vec(&v).expect("json body"))
            .unwrap_or_default();
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let val = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
        (status, val)
    }

    async fn wait_provider_started(&self) {
        let deadline = Instant::now() + Duration::from_secs(10);
        while Instant::now() < deadline {
            if self.pid_file.exists()
                && fs::read_to_string(&self.pid_file).is_ok_and(|raw| !raw.trim().is_empty())
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        panic!("timed out waiting for fake provider process to start");
    }
}

impl Drop for StopReasonFx {
    fn drop(&mut self) {
        if let Ok(raw) = fs::read_to_string(&self.pid_file) {
            for line in raw.lines() {
                if let Ok(pid) = line.trim().parse::<u32>() {
                    let _ = std::process::Command::new("/bin/kill")
                        .args(["-KILL", &pid.to_string()])
                        .status();
                }
            }
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_slow_provider(path: &Path, pid_path: &Path) {
    let body = format!(
        "#!/bin/sh\necho $$ >> '{}'\nsleep 30\nprintf '{{\"type\":\"result\",\"subtype\":\"success\",\"result\":\"late\"}}\\n'\nexit 0\n",
        pid_path.display()
    );
    fs::write(path, body).expect("write fake provider");
    let mut perms = fs::metadata(path).expect("metadata").permissions();
    perms.set_mode(0o755);
    fs::set_permissions(path, perms).expect("chmod");
}

#[tokio::test]
async fn stop_live_turn_records_user_stop_reason_e2e() {
    let mut fx = StopReasonFx::start().await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "cwd": fx.repo_dir.display().to_string(),
                "title": "Stop Reason Live Test",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let session_id = created["session"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .expect("session id")
        .to_string();

    let (st, msg_resp) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": "hold open for stop" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg_resp}");
    let turn_id = msg_resp["turnId"].as_str().expect("turn id").to_string();

    fx.wait_provider_started().await;

    let (st, stop_resp) = fx
        .req(
            Method::POST,
            &format!("/api/sessions/{session_id}/stop"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stop_resp}");

    let (st, detail) = fx
        .req(Method::GET, &format!("/api/sessions/{session_id}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    let turn = detail["turns"]
        .as_array()
        .expect("turns array")
        .iter()
        .find(|t| t["id"] == turn_id)
        .expect("stopped turn");
    assert_eq!(turn["status"], "interrupted");
    assert_eq!(turn["stopReason"], "user_stop");

    let db = fx.db();
    let event_payload: Value = db
        .with_conn(|conn| {
            let raw: String = conn.query_row(
                "SELECT payload FROM events WHERE session_id = ?1 AND type = 'agent.turn.completed' ORDER BY seq DESC LIMIT 1",
                [&session_id],
                |r| r.get(0),
            )?;
            Ok(serde_json::from_str(&raw)?)
        })
        .expect("completed event");
    assert_eq!(event_payload["stopReason"], "user_stop");
    assert_eq!(event_payload["turn"]["stopReason"], "user_stop");
    db.close().expect("close db");

    fx.stop_server().await;
}

#[tokio::test]
async fn restart_over_orphaned_running_turn_records_server_restart_reason_e2e() {
    let mut fx = StopReasonFx::start().await;

    let (st, created) = fx
        .req(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "cwd": fx.repo_dir.display().to_string(),
                "title": "Restart Orphan Reason Test",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let session_id = created["session"]["id"]
        .as_str()
        .or_else(|| created["id"].as_str())
        .expect("session id")
        .to_string();
    let thread_id = created["session"]["rootThreadId"]
        .as_str()
        .or_else(|| created["rootThreadId"].as_str())
        .unwrap_or(&session_id)
        .to_string();

    fx.stop_server().await;

    let orphan_turn_id = "turn-orphan-restart-e2e";
    let db = fx.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO threads (session_id, id, created_at)
             VALUES (?1, ?2, '2026-12-26T00:00:00Z')",
            af_desk_db::rusqlite::params![&session_id, &thread_id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at)
             VALUES (?1, ?2, ?3, 'running', '2026-12-26T00:00:01Z')",
            af_desk_db::rusqlite::params![&session_id, orphan_turn_id, &thread_id],
        )?;
        conn.execute(
            "UPDATE sessions SET status = 'running', updated_at = '2026-12-26T00:00:01Z'
             WHERE id = ?1",
            [&session_id],
        )?;
        Ok(())
    })
    .expect("seed orphan running turn");
    db.close().expect("close db");

    fx.spawn_server().await;

    let (st, detail) = fx
        .req(Method::GET, &format!("/api/sessions/{session_id}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    let turn = detail["turns"]
        .as_array()
        .expect("turns array")
        .iter()
        .find(|t| t["id"] == orphan_turn_id)
        .expect("recovered orphan turn");
    assert_eq!(turn["status"], "interrupted");
    assert_eq!(turn["stopReason"], "server_restart");

    fx.stop_server().await;
}
