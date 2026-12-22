//! A provider that exists only in the registry and in one adapter reaches its first answer.
#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::features::af_cli::attach_plan::exec_args_has_non_interactive_permission;
use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "fourth-provider-token-0123456789abcdef";
const NEW: SupportedProvider = SupportedProvider::Synthetic;

struct Install {
    root: PathBuf,
}

impl Install {
    fn existing_before_the_provider_was_registered(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!("af-fourth-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        for dir in ["lock", "data", "home", "bin", "repo"] {
            fs::create_dir_all(root.join(dir)).expect("create dir");
        }
        fs::write(
            root.join("data/settings.json"),
            json!({"providers": {"allowlist": [
                {"provider": "claude", "model": "default", "account": "default"}
            ]}})
            .to_string(),
        )
        .expect("write settings");
        let cli = root.join("bin").join(NEW.descriptor().binary_name);
        fs::write(
            &cli,
            "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"result\",\"result\":\"first answer\",\"session_id\":\"synthetic-s-1\"}'\n",
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        Self { root }
    }

    async fn boot(&self) -> RunningServer {
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home: self.root.join("lock"),
            data_dir: Some(self.root.join("data")),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.2.0-fourth".to_string(),
            instance_id: "fourth".to_string(),
            attach_port: None,
            headless_host: true,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(
            cfg,
            self.root.join("home"),
            self.root.join("bin"),
            true,
        )
        .await
        .expect("spawn server");
        srv.set_test_provider_bin(Some(
            self.root.join("bin").join(NEW.descriptor().binary_name),
        ));
        srv
    }

    fn allowlist_ids(&self) -> Vec<String> {
        af_desk_db::settings::read_provider_allowlist(&af_desk_db::read_settings_json(
            &self.root.join("data"),
        ))
        .expect("allowlist")
        .into_iter()
        .map(|entry| entry.provider)
        .collect()
    }
}

async fn call(port: u16, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(body.to_string())))
        .expect("request");
    let res = sender.send_request(req).await.expect("send");
    let status = res.status();
    let raw = res.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn first_answer(port: u16, repo: &Path) -> Result<String, (StatusCode, Value)> {
    let (status, created) = call(
        port,
        Method::POST,
        "/api/sessions",
        json!({"provider": NEW.id(), "text": "hello", "cwd": repo.display().to_string()}),
    )
    .await;
    if status != StatusCode::CREATED {
        return Err((status, created["error"]["code"].clone()));
    }
    let sid = created["sessionId"].as_str().expect("sessionId");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (_, snap) = call(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            Value::Null,
        )
        .await;
        let answer = snap["items"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|item| item["item"]["kind"] == "assistant_message");
        if snap["session"]["status"] == "idle"
            && let Some(answer) = answer
        {
            return Ok(answer["item"].to_string());
        }
        assert!(tokio::time::Instant::now() < deadline, "no answer: {snap}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_fourth_provider_goes_from_registration_to_its_first_answer() {
    let install = Install::existing_before_the_provider_was_registered("answer");
    let repo = install.root.join("repo");
    let srv = install.boot().await;

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    let sent = snapshot["providers"]
        .as_array()
        .expect("providers")
        .iter()
        .find(|provider| provider["id"] == NEW.id())
        .expect("new provider in snapshot");
    assert_eq!(sent["displayName"], NEW.descriptor().display_name);
    assert_eq!(sent["enabled"], true);
    assert_eq!(install.allowlist_ids(), ["claude", NEW.id()]);

    let answer = first_answer(srv.port(), &repo).await.expect("answer");
    assert!(answer.contains("first answer"), "{answer}");

    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_removed_fourth_provider_stays_refused_after_a_restart() {
    let install = Install::existing_before_the_provider_was_registered("removed");
    let repo = install.root.join("repo");
    let srv = install.boot().await;
    let (status, body) = call(
        srv.port(),
        Method::PATCH,
        "/api/settings",
        json!({"providers": {"allowlist": [
            {"provider": "claude", "model": "default", "account": "default"}
        ]}}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    srv.shutdown().await;

    let srv = install.boot().await;
    assert_eq!(install.allowlist_ids(), ["claude"]);
    assert_eq!(
        first_answer(srv.port(), &repo).await,
        Err((StatusCode::CONFLICT, json!("model_not_allowed")))
    );

    let _ = fs::remove_dir_all(&install.root);
}

#[test]
fn a_fourth_provider_never_receives_the_permission_flags_of_the_cli_whose_output_it_shares() {
    let same_output = SupportedProvider::ALL
        .into_iter()
        .find(|other| {
            *other != NEW && other.descriptor().turn.output == NEW.descriptor().turn.output
        })
        .expect("a provider with the same output format");
    let bypass: Vec<String> = WorkerAutonomyPreset::FullBypass
        .exec_args(same_output)
        .iter()
        .map(ToString::to_string)
        .collect();
    assert!(exec_args_has_non_interactive_permission(
        same_output,
        &bypass
    ));
    assert!(!exec_args_has_non_interactive_permission(NEW, &bypass));
    for preset in [
        WorkerAutonomyPreset::Interactive,
        WorkerAutonomyPreset::WorkspaceAuto,
        WorkerAutonomyPreset::FullBypass,
    ] {
        assert!(preset.exec_args(NEW).is_empty(), "{preset:?}");
    }
}
