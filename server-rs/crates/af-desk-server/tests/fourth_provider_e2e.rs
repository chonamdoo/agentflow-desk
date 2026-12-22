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

#[tokio::test]
async fn owner_enable_without_allowlist_records_seed_so_removed_fourth_provider_stays_refused_after_restart()
 {
    let install = Install::existing_before_the_provider_was_registered("owner-enable-seed");
    let repo = install.root.join("repo");
    fs::write(
        install.root.join("data/settings.json"),
        json!({"providers": {"disabled": ["codex"]}}).to_string(),
    )
    .expect("write settings without allowlist");
    let db = af_desk_db::DeskDb::open(
        &install.root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.patch_settings_json_for_actor(
        &install.root.join("data"),
        &json!({"providers": {"disabled": []}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner enables codex without allowlist");
    assert!(install.allowlist_ids().contains(&NEW.id().to_string()));
    let kept: Vec<Value> = af_desk_db::settings::read_provider_allowlist(
        &af_desk_db::read_settings_json(&install.root.join("data")),
    )
    .expect("allowlist")
    .into_iter()
    .filter(|entry| entry.provider != NEW.id())
    .map(|entry| {
        json!({
            "provider": entry.provider,
            "model": entry.model,
            "account": entry.account,
        })
    })
    .collect();
    db.patch_settings_json_for_actor(
        &install.root.join("data"),
        &json!({"providers": {"allowlist": kept}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner removes fourth provider");
    drop(db);

    let srv = install.boot().await;
    assert!(!install.allowlist_ids().contains(&NEW.id().to_string()));
    assert_eq!(
        first_answer(srv.port(), &repo).await,
        Err((StatusCode::CONFLICT, json!("model_not_allowed")))
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn non_storable_binding_harnesses_return_400_and_fourth_provider_subscription_uses_registry()
{
    let install = Install::existing_before_the_provider_was_registered("binding-and-sub");
    let srv = install.boot().await;

    let storable: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .filter_map(|provider| provider.provider_id().registration().bot_binding_harness)
        .collect();
    assert_eq!(storable, ["claude-code", "codex", "agy"]);
    for accepted in &storable {
        let (status, body) = call(
            srv.port(),
            Method::PUT,
            &format!("/api/bots/provider-bindings/bind-{accepted}"),
            json!({"harness": accepted, "model": "model-1", "authMode": "none"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{accepted}: {body}");
    }
    let (_, listed) = call(
        srv.port(),
        Method::GET,
        "/api/bots/provider-bindings",
        Value::Null,
    )
    .await;
    for accepted in &storable {
        assert!(
            listed["bindings"].as_array().is_some_and(|bindings| {
                bindings.iter().any(|b| {
                    b["bindingId"] == format!("bind-{accepted}") && b["harness"] == *accepted
                })
            }),
            "{accepted}: {listed}"
        );
    }

    for rejected in ["claude", "antigravity", NEW.id()] {
        let (status, body) = call(
            srv.port(),
            Method::PUT,
            "/api/bots/provider-bindings/bind-fourth-bad",
            json!({
                "harness": rejected,
                "model": "synthetic-1",
                "authMode": "none"
            }),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{rejected}: {body}");
        assert_eq!(
            body["error"]["code"], "unsupported_harness",
            "{rejected}: {body}"
        );
    }
    srv.shutdown().await;

    let db = af_desk_db::DeskDb::open(
        &install.root.join("data/agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.create_bot(&json!({
        "botId": "bot-fourth",
        "slug": "bot-fourth",
        "displayName": "Fourth Bot"
    }))
    .expect("create bot");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
             VALUES ('acc-fourth-api', ?1, 'Fourth API', 'api_key', 1, 'host_default', 'vault:fourth', 't', 't')",
            [NEW.id()],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
            af_desk_db::rusqlite::params![
                "bot_provider_pref:bot-fourth",
                json!({ "harness": NEW.id(), "accountId": "acc-fourth-api" }).to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed fourth provider api_key preference");
    assert!(
        !db.bot_requires_owner_only_chat("bot-fourth")
            .expect("read_bots subscription check for registered fourth provider"),
        "registered fourth provider with verified api_key must not require subscription"
    );

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_accounts \
             (id, provider_kind, label, auth_mode, enabled, profile_isolation, vault_secret_ref, created_at, updated_at) \
             VALUES ('acc-unknown-api', 'never-registered', 'Unknown API', 'api_key', 1, 'host_default', 'vault:u', 't', 't')",
            [],
        )?;
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
            af_desk_db::rusqlite::params![
                "bot_provider_pref:bot-fourth",
                json!({ "harness": "never-registered", "accountId": "acc-unknown-api" }).to_string(),
            ],
        )?;
        Ok(())
    })
    .expect("seed unregistered provider preference");
    assert!(
        db.bot_requires_owner_only_chat("bot-fourth")
            .expect("read_bots subscription check for unregistered provider")
    );
    let _ = fs::remove_dir_all(&install.root);
}
