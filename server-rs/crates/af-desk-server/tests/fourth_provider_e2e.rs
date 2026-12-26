//! A provider that exists only in the registry and in one adapter reaches its first answer.
#![forbid(unsafe_code)]

use std::fs;
use std::time::Duration;

use af_desk_server::features::af_cli::attach_plan::exec_args_has_non_interactive_permission;
use af_desk_server::features::af_cli::cli::WorkerAutonomyPreset;
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

mod fourth_provider;

use fourth_provider::{Install, by, call, item};

const NEW: SupportedProvider = SupportedProvider::Synthetic;

#[tokio::test]
async fn a_fourth_provider_goes_from_registration_to_its_first_answer() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "answer");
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
    assert_eq!(
        install.allowlist_ids(),
        ["claude", NEW.id(), SupportedProvider::SyntheticLocal.id()]
    );

    let answer = install
        .first_answer(srv.port(), NEW.id())
        .await
        .expect("answer");
    assert!(answer.contains("first answer"), "{answer}");

    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_removed_fourth_provider_stays_refused_after_a_restart() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "removed");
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
        install.first_answer(srv.port(), NEW.id()).await,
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
    let install = Install::existing_before_the_provider_was_registered(NEW, "owner-enable-seed");
    fs::write(
        install.root.join("data/settings.json"),
        json!({"providers": {"disabled": ["codex"]}}).to_string(),
    )
    .expect("write settings without allowlist");
    let db = install.open_db();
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
        install.first_answer(srv.port(), NEW.id()).await,
        Err((StatusCode::CONFLICT, json!("model_not_allowed")))
    );
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn non_storable_binding_harnesses_return_400_and_fourth_provider_subscription_uses_registry()
{
    let install = Install::existing_before_the_provider_was_registered(NEW, "binding-and-sub");
    let srv = install.boot().await;

    let storable: Vec<&str> = SupportedProvider::ALL
        .into_iter()
        .map(|provider| provider.provider_id().registration().bot_binding_harness)
        .collect();
    assert_eq!(storable[..3], ["claude-code", "codex", "agy"]);
    assert!(storable.contains(&NEW.id()), "{storable:?}");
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

    for rejected in [
        "claude",
        "antigravity",
        "synthetic-cli",
        "never-registered",
        "opencode",
    ] {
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

    let db = install.open_db();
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

#[tokio::test]
async fn fourth_provider_refuses_history_preview_and_uses_registry_label_in_usage_report() {
    assert!(!NEW.descriptor().capabilities.history_hide);
    let install = Install::whose_cli_prints(
        NEW,
        "history-and-usage-label",
        r#"{"type":"result","result":"first answer","session_id":"synthetic-s-1","usage":{"input_tokens":12,"output_tokens":3}}"#,
    );
    let srv = install.boot().await;

    let (status, history) = call(
        srv.port(),
        Method::GET,
        &format!("/api/providers/{}/history", NEW.id()),
        Value::Null,
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT, "{history}");
    assert_eq!(history["error"]["code"], "unsupported", "{history}");
    let message = history["error"]["message"]
        .as_str()
        .expect("history error message");
    assert!(message.contains(NEW.id()), "{message}");
    assert!(message.contains("no history"), "{message}");

    let snapshot = install
        .first_turn(srv.port(), NEW.id())
        .await
        .expect("turn");
    assert!(item(&snapshot, "assistant_message").is_some(), "{snapshot}");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let report = loop {
        let (status, body) = call(srv.port(), Method::GET, "/api/usage/report", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if body["totals"]["turns"] == 1 {
            break body;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "usage report missing turn: {body}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };

    let bucket = by(&report["byProvider"], |row| row["key"] == NEW.id())
        .expect("provider bucket in usage report");
    assert_eq!(bucket["label"], NEW.descriptor().display_name, "{bucket}");

    let series = by(&report["series"]["provider"], |row| row["key"] == NEW.id())
        .expect("provider series in usage report");
    assert_eq!(series["label"], NEW.descriptor().display_name, "{series}");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}
