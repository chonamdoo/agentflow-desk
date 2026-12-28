use std::fs;
use std::time::Duration;

use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{FIRST_ANSWER, Install, call};

async fn send(port: u16, chat: &str, message: Value) -> Value {
    let path = format!("/api/sessions/{chat}");
    let (_, before) = call(port, Method::GET, &path, Value::Null).await;
    let earlier = before["turns"].as_array().map_or(0, Vec::len);
    let (status, sent) = call(port, Method::POST, &format!("{path}/messages"), message).await;
    assert_eq!(status, StatusCode::OK, "{sent}");
    tokio::time::timeout(Duration::from_secs(20), async {
        loop {
            let (_, detail) = call(port, Method::GET, &path, Value::Null).await;
            let turns = detail["turns"].as_array().map_or(0, Vec::len);
            if turns > earlier && detail["session"]["status"] != "running" {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    })
    .await
    .expect("turn ends")
}

#[tokio::test]
async fn a_bot_call_keeps_the_chosen_account_of_a_provider_known_only_to_the_registry() {
    for (provider, model, auth_mode, isolation) in [
        (
            SupportedProvider::Synthetic,
            "synthetic-1",
            "subscription_cli",
            "isolated_dir",
        ),
        (
            SupportedProvider::SyntheticLocal,
            "synthetic-local-1",
            "local_none",
            "host_default",
        ),
    ] {
        let install =
            Install::existing_before_the_provider_was_registered(provider, "chat-account");
        fs::write(
            install.root.join("data/settings.json"),
            json!({"models": {"custom": {(provider.id()): [model]}}}).to_string(),
        )
        .expect("no allowlist");
        let homes = install.root.join("homes");
        fs::write(
            install.cli(),
            format!(
                "#!/bin/sh\n/bin/cat >/dev/null\nprintf '%s\\n' \"${{SYNTHETIC_HOME:-host}}\" >> '{}'\nprintf '%s\\n' '{FIRST_ANSWER}'\n",
                homes.display()
            ),
        )
        .expect("write cli");
        let db = install.open_db();
        db.with_conn(|conn| {
            for id in ["acc-other", "acc-used"] {
                let profile = (isolation == "isolated_dir").then(|| format!("profiles/{id}"));
                conn.execute(
                    "INSERT INTO provider_accounts \
                     (id, provider_kind, label, auth_mode, enabled, profile_isolation, \
                      profile_dir, created_at, updated_at) \
                     VALUES (?1, ?2, ?1, ?3, 1, ?4, ?5, 't', 't')",
                    af_desk_db::rusqlite::params![id, provider.id(), auth_mode, isolation, profile],
                )?;
                fs::create_dir_all(install.root.join("data/profiles").join(id))
                    .expect("profile dir");
            }
            Ok(())
        })
        .expect("seed accounts");
        drop(db);
        let srv = install.boot().await;
        install.seed_host_account_models(&srv).await;

        let (status, bot) = call(
            srv.port(),
            Method::POST,
            "/api/bots",
            json!({
                "botId": "bot-helper",
                "slug": "helper",
                "displayName": "Helper",
                "role": "assistant",
                "agentHarness": "codex",
                "subagentConfig": { "mode": "off" }
            }),
        )
        .await;
        assert!(status.is_success(), "{bot}");
        let (status, made) = call(
            srv.port(),
            Method::POST,
            "/api/sessions",
            json!({
                "provider": provider.id(),
                "accountId": "acc-used",
                "cwd": install.root.join("repo").display().to_string(),
            }),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{made}");
        let chat = made["sessionId"].as_str().expect("sessionId");

        let first = send(srv.port(), chat, json!({ "text": "earlier words" })).await;
        assert_eq!(first["turns"][0]["status"], "completed", "{first}");
        let called = send(
            srv.port(),
            chat,
            json!({
                "text": "@helper check this",
                "modelSelection": {
                    "provider": provider.id(),
                    "accountId": format!("host:{}", provider.id()),
                    "model": "default"
                }
            }),
        )
        .await;
        assert_eq!(called["session"]["accountId"], "acc-used", "{called}");
        let answered = send(srv.port(), chat, json!({ "text": "next words" })).await;
        assert_eq!(answered["turns"][2]["status"], "completed", "{answered}");
        assert_eq!(answered["session"]["accountId"], "acc-used", "{answered}");
        let ran = fs::read_to_string(&homes).expect("cli calls");
        assert!(!ran.contains("profiles/acc-other"), "{ran}");
        if isolation == "isolated_dir" {
            let last = ran.lines().last().expect("last call");
            assert!(last.ends_with("profiles/acc-used"), "{ran}");
        }
        let _ = fs::remove_dir_all(&install.root);
    }
}
