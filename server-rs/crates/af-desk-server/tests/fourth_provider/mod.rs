use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

mod bot_answer;
mod bot_binding;
mod chat_account;
mod compaction;
mod factory_worker;
mod missing_features;
mod unregistered;

const TOKEN: &str = "fourth-provider-token-0123456789abcdef";
const FIRST_ANSWER: &str =
    r#"{"type":"result","result":"first answer","session_id":"synthetic-s-1"}"#;

pub struct Install {
    pub root: PathBuf,
    provider: SupportedProvider,
}

impl Install {
    pub fn existing_before_the_provider_was_registered(
        provider: SupportedProvider,
        label: &str,
    ) -> Self {
        Self::whose_cli_prints(provider, label, FIRST_ANSWER)
    }

    pub fn whose_cli_prints(provider: SupportedProvider, label: &str, line: &str) -> Self {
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
        let install = Self { root, provider };
        let cli = install.cli();
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nif [ \"$1\" = \"-p\" ]; then\n  printf '%s\\0' \"$@\" >> '{}'\nfi\nprintf '%s\\n' '{line}'\n",
                install.root.join("argv").display()
            ),
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        install
    }

    fn cli(&self) -> PathBuf {
        self.root
            .join("bin")
            .join(self.provider.descriptor().binary_name)
    }

    pub fn turn_args(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("argv"))
            .expect("read argv")
            .split_terminator('\0')
            .map(ToString::to_string)
            .collect()
    }

    pub fn open_db(&self) -> DeskDb {
        DeskDb::open(
            &self.root.join("data/agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db")
    }

    pub fn config(&self) -> Config {
        Config {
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
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        }
    }

    pub async fn boot(&self) -> RunningServer {
        let srv = spawn_server_with_isolated_discovery(
            self.config(),
            self.root.join("home"),
            self.root.join("bin"),
            true,
        )
        .await
        .expect("spawn server");
        srv.set_test_provider_bin(Some(self.cli()));
        srv.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                self.root.join("bin"),
                self.root.join("home"),
                Duration::from_secs(2),
            )),
            Some(Duration::from_secs(60)),
        );
        srv
    }

    pub async fn seed_host_account_models(&self, srv: &RunningServer) {
        let data_dir = self.root.join("data");
        let account_id = format!("host:{}", self.provider.id());
        srv.state()
            .model_discovery
            .seed_test_synthetic_account_models(&data_dir, &account_id, self.provider)
            .await
            .expect("seed synthetic account models");
    }

    pub fn allowlist_ids(&self) -> Vec<String> {
        af_desk_db::settings::read_provider_allowlist(&af_desk_db::read_settings_json(
            &self.root.join("data"),
        ))
        .expect("allowlist")
        .into_iter()
        .map(|entry| entry.provider)
        .collect()
    }

    pub async fn first_turn(
        &self,
        port: u16,
        provider_id: &str,
    ) -> Result<Value, (StatusCode, Value)> {
        let (status, created) = call(
            port,
            Method::POST,
            "/api/sessions",
            json!({
                "provider": provider_id,
                "text": "hello",
                "cwd": self.root.join("repo").display().to_string(),
            }),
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
            if snap["session"]["status"] == "idle"
                && ["assistant_message", "error"]
                    .iter()
                    .any(|kind| item(&snap, kind).is_some())
            {
                return Ok(snap);
            }
            assert!(tokio::time::Instant::now() < deadline, "no answer: {snap}");
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    pub async fn first_answer(
        &self,
        port: u16,
        provider_id: &str,
    ) -> Result<String, (StatusCode, Value)> {
        let snap = self.first_turn(port, provider_id).await?;
        let answer = item(&snap, "assistant_message");
        assert!(answer.is_some(), "the turn failed: {snap}");
        Ok(answer.map(ToString::to_string).unwrap_or_default())
    }
}

pub fn item<'a>(snapshot: &'a Value, kind: &str) -> Option<&'a Value> {
    by(&snapshot["items"], |row| row["item"]["kind"] == kind).map(|row| &row["item"])
}

pub fn by(rows: &Value, matches: impl Fn(&Value) -> bool) -> Option<&Value> {
    rows.as_array()?.iter().find(|row| matches(row))
}

pub async fn call(port: u16, method: Method, path: &str, body: Value) -> (StatusCode, Value) {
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
