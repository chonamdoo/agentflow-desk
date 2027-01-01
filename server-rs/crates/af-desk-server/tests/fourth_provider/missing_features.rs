use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::capability_gaps::{capability_gap_problems, closed_capabilities};
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call, item};

const LOCAL: SupportedProvider = SupportedProvider::SyntheticLocal;
const WITH_LOGIN: SupportedProvider = SupportedProvider::Synthetic;
const NO_LOGIN_COMMAND: &str = "Synthetic Local runs without a login command";
const CAPABILITY_GAPS: &str = include_str!("../../../../../tools/provider-capability-gaps.txt");

#[test]
fn a_newly_registered_provider_must_name_an_issue_for_each_closed_capability() {
    let gaps: Vec<String> = [WITH_LOGIN, LOCAL]
        .into_iter()
        .flat_map(|provider| {
            closed_capabilities(provider)
                .into_iter()
                .map(move |capability| format!("{} {capability}", provider.id()))
        })
        .collect();
    assert_eq!(capability_gap_problems(CAPABILITY_GAPS).len(), gaps.len());

    let numbered: String = gaps.iter().map(|gap| format!("{gap} #1\n")).collect();
    assert_eq!(
        capability_gap_problems(&format!("{CAPABILITY_GAPS}{numbered}")),
        Vec::<String>::new()
    );
}

#[tokio::test]
async fn a_provider_without_a_login_is_ready_once_installed_and_never_offers_a_login_command() {
    let install = Install::existing_before_the_provider_was_registered(LOCAL, "no-login");
    let db = install.open_db();
    db.with_conn(|conn| {
        for provider in [LOCAL, WITH_LOGIN] {
            conn.execute(
                "INSERT INTO provider_accounts \
                 (id, provider_kind, label, auth_mode, enabled, profile_isolation, created_at, updated_at) \
                 VALUES (?1, ?2, ?2, 'subscription_cli', 1, 'host_default', 't', 't')",
                af_desk_db::rusqlite::params![format!("acc-{}", provider.id()), provider.id()],
            )?;
        }
        Ok(())
    })
    .expect("seed accounts");
    drop(db);
    let srv = install.boot().await;

    let (status, setup) = call(srv.port(), Method::GET, "/api/setup/status", Value::Null).await;
    assert_eq!(status, StatusCode::OK, "{setup}");
    assert_eq!(setup["ready"], true, "{setup}");
    let check = by(&setup["checks"], |row| row["id"] == LOCAL.id()).expect("local check");
    assert_eq!(check["installed"], true, "{check}");
    assert_eq!(check["state"], "ok", "{check}");
    assert_eq!(check["loginDeferredToSession"], false, "{check}");
    assert_eq!(check["loggedIn"], Value::Null, "{check}");
    assert_eq!(check["fix"], Value::Null, "{check}");

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    let (_, listed) = call(
        srv.port(),
        Method::GET,
        "/api/providers/contracts",
        Value::Null,
    )
    .await;
    for (provider, login_command) in [
        (LOCAL, Value::Null),
        (WITH_LOGIN, json!("synthetic-cli login")),
    ] {
        let sent = by(&snapshot["providers"], |row| row["id"] == provider.id())
            .expect("provider in snapshot");
        assert_eq!(sent["loginCommand"], login_command, "{sent}");
        let contract = by(&listed["contracts"], |row| row["id"] == provider.id())
            .expect("provider in contracts");
        let has_login = !login_command.is_null();
        assert_eq!(contract["auth"]["allowsCliLogin"], has_login, "{contract}");
        assert_eq!(
            contract["auth"]["allowsUnauthenticatedLocal"], !has_login,
            "{contract}"
        );
    }

    for (path, code) in [
        ("/api/setup/login/ID", "unknown_tool"),
        (
            "/api/provider-accounts/acc-ID/login-command",
            "unknown_provider",
        ),
    ] {
        let (status, refused) = call(
            srv.port(),
            Method::POST,
            &path.replace("ID", LOCAL.id()),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{path}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{path}: {refused}");
        assert_eq!(
            refused["error"]["message"], NO_LOGIN_COMMAND,
            "{path}: {refused}"
        );
        let (status, offered) = call(
            srv.port(),
            Method::POST,
            &path.replace("ID", WITH_LOGIN.id()),
            json!({}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{path}: {offered}");
        assert_eq!(
            offered["command"], "synthetic-cli login",
            "{path}: {offered}"
        );
    }

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn an_auth_failure_of_a_provider_without_a_login_does_not_tell_the_owner_to_log_in() {
    let install = Install::whose_cli_prints(
        LOCAL,
        "no-login-auth-failure",
        r#"{"type":"result","subtype":"success","is_error":true,"result":"OAuth token has expired, please log in","session_id":"local-s-1","api_error_status":401}"#,
    );
    let srv = install.boot().await;

    let snapshot = install
        .first_turn(srv.port(), LOCAL.id())
        .await
        .expect("turn");
    let error = &item(&snapshot, "error").expect("error item")["error"];
    assert_eq!(error["code"], "auth_required", "{error}");
    let message = error["message"].as_str().expect("message");
    assert!(message.contains("로그인 명령이 없습니다"), "{message}");
    assert!(!message.contains("설정에서 로그인"), "{message}");

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_provider_without_price_limits_mcp_or_tools_answers_and_reports_each_as_unknown() {
    let install = Install::whose_cli_prints(
        LOCAL,
        "no-extras",
        r#"{"type":"result","result":"first answer","session_id":"local-s-1","usage":{"input_tokens":12,"output_tokens":3}}"#,
    );
    let db = install.open_db();
    db.upsert_mcp_install(&json!({
        "installId": "ext-local",
        "catalogId": "custom",
        "name": "Ext Local",
        "publisher": "test",
        "trustTier": "community_pinned",
        "category": "dev_code",
        "transport": "stdio",
        "riskTier": "read_only",
        "pinnedVersion": "1.0.0",
        "enabled": true,
        "ownerConfirmed": true,
        "specWithoutSecrets": {"type": "stdio", "command": "echo", "args": ["ok"]},
        "targetProviders": [LOCAL.id()],
        "targetBotIds": []
    }))
    .expect("install mcp");
    let (_, ext_local_cas) = db
        .get_mcp_install_with_snapshot("ext-local")
        .expect("cas snapshot");
    db.record_mcp_install_test_result(
        "ext-local",
        true,
        None,
        Some(&"b".repeat(64)),
        &[json!({"name": "ping_ext", "description": "Ping"})],
        &ext_local_cas,
    )
    .expect("mark mcp tested")
    .expect("cas match");
    drop(db);
    let srv = install.boot().await;

    let snapshot = install
        .first_turn(srv.port(), LOCAL.id())
        .await
        .expect("turn");
    let answer = item(&snapshot, "assistant_message").expect("answer");
    assert!(answer.to_string().contains("first answer"), "{answer}");
    let args = install.turn_args();
    let flags: Vec<&str> = args
        .iter()
        .map(String::as_str)
        .filter(|arg| arg.starts_with("--"))
        .collect();
    assert!(flags.contains(&"--no-tools"), "{args:?}");
    assert!(!flags.iter().any(|flag| flag.contains("mcp")), "{args:?}");

    let sid = snapshot["session"]["id"].as_str().expect("session id");
    let (_, usage) = call(
        srv.port(),
        Method::GET,
        &format!("/api/usage/sessions/{sid}"),
        Value::Null,
    )
    .await;
    assert_eq!(usage["totals"]["turns"], 1, "{usage}");
    assert_eq!(usage["totals"]["inputTokens"], 12, "{usage}");
    assert_eq!(usage["totals"]["costStatus"], "unknown", "{usage}");
    assert_eq!(usage["totals"]["resolvedCostUsd"], Value::Null, "{usage}");
    assert_eq!(usage["totals"]["unpricedTurns"], 1, "{usage}");

    let (_, limits) = call(
        srv.port(),
        Method::GET,
        "/api/usage/limits?headroom=new_task",
        Value::Null,
    )
    .await;
    assert!(
        by(&limits["windows"], |row| row["provider"] == LOCAL.id()).is_none(),
        "{limits}"
    );
    let headroom = by(&limits["headroom"]["candidates"], |row| {
        row["provider"] == LOCAL.id()
    })
    .expect("headroom candidate");
    assert_eq!(headroom["eligibility"], "blocked", "{headroom}");
    assert_eq!(headroom["reason"], "not_tracked", "{headroom}");
    assert_eq!(
        headroom["limitingRemainingPercent"],
        Value::Null,
        "{headroom}"
    );

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn custom_mcp_install_attaches_only_after_connection_test_across_all_providers() {
    use af_desk_server::mcp_marketplace_runtime::{
        ExternalMcpScope, maybe_prepare_external_mcp_installs_with_class_b_off,
    };
    use af_desk_server::providers::{IsolationScope, ResolvedPermission};
    use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};

    let install = Install::existing_before_the_provider_was_registered(
        WITH_LOGIN,
        "custom-mcp-connection-gate",
    );
    let srv = install.boot().await;
    let state = srv.state();
    let db = std::sync::Arc::clone(state.db.as_ref().expect("db"));
    let vault = std::sync::Arc::clone(&state.vault);
    let data_dir = install.root.join("data");

    let mcp_script = install.root.join("fake-custom-mcp.sh");
    std::fs::write(
        &mcp_script,
        r#"#!/bin/sh
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"custom-gate-mcp","version":"1.0.0"}}}\n' ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"ping_custom","description":"Ping","inputSchema":{"type":"object","properties":{}}}]}}\n'
      exit 0 ;;
  esac
done
"#,
    )
    .expect("write fake mcp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&mcp_script, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake mcp");
    }

    let (st, created) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": mcp_script.display().to_string(),
                "args": []
            }
        }),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(created["install"]["lastTestOk"], Value::Null, "{created}");
    assert_eq!(
        created["install"]["riskTier"], "mutating_requires_approval",
        "{created}"
    );
    assert!(SupportedProvider::ALL.len() >= 4);

    let full_perm = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );
    for provider in SupportedProvider::ALL {
        let before = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            before.is_none(),
            "untested custom MCP must not attach for {}",
            provider.id()
        );
    }

    let (test_st, tested) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/installs/custom-unseen-gate/test",
        json!({}),
    )
    .await;
    assert_eq!(test_st, StatusCode::OK, "{tested}");
    assert_eq!(tested["install"]["lastTestOk"], true, "{tested}");

    for provider in SupportedProvider::ALL {
        let after = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await
        .unwrap_or_else(|| panic!("tested custom MCP must attach for {}", provider.id()));
        assert_eq!(after.attachment.servers.len(), 1);
        assert_eq!(after.attachment.servers[0].install_id, "custom-unseen-gate");
    }

    let (re_st, reinstalled) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": mcp_script.display().to_string(),
                "args": ["--updated"]
            }
        }),
    )
    .await;
    assert_eq!(re_st, StatusCode::CREATED, "{reinstalled}");
    assert_eq!(
        reinstalled["install"]["lastTestOk"],
        Value::Null,
        "{reinstalled}"
    );
    for provider in SupportedProvider::ALL {
        let after_update = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            after_update.is_none(),
            "updated custom MCP must wait for re-test for {}",
            provider.id()
        );
    }

    let (no_args_st, no_args_installed) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "spec": {
                "type": "stdio",
                "command": mcp_script.display().to_string()
            },
            "secrets": { "API_TOKEN": "token-v1" }
        }),
    )
    .await;
    assert_eq!(no_args_st, StatusCode::CREATED, "{no_args_installed}");
    assert_eq!(
        no_args_installed["install"]["specWithoutSecrets"]["args"],
        json!([]),
        "{no_args_installed}"
    );
    assert_eq!(
        no_args_installed["install"]["lastTestOk"],
        Value::Null,
        "{no_args_installed}"
    );

    let (test2_st, tested2) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/installs/custom-unseen-gate/test",
        json!({}),
    )
    .await;
    assert_eq!(test2_st, StatusCode::OK, "{tested2}");
    assert_eq!(tested2["install"]["lastTestOk"], true, "{tested2}");

    for provider in SupportedProvider::ALL {
        let attached = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await
        .unwrap_or_else(|| {
            panic!(
                "tested custom MCP without args must attach for {}",
                provider.id()
            )
        });
        assert_eq!(attached.attachment.servers.len(), 1);
        assert_eq!(
            attached.attachment.servers[0].install_id,
            "custom-unseen-gate"
        );
    }

    let (secret_st, secret_reinstalled) = call(
        srv.port(),
        Method::POST,
        "/api/mcp-marketplace/install",
        json!({
            "installId": "custom-unseen-gate",
            "catalogId": "custom",
            "name": "Custom Unseen Gate",
            "transport": "stdio",
            "confirmedByOwner": true,
            "spec": {
                "type": "stdio",
                "command": mcp_script.display().to_string()
            },
            "secrets": { "API_TOKEN": "token-v2" }
        }),
    )
    .await;
    assert_eq!(secret_st, StatusCode::CREATED, "{secret_reinstalled}");
    assert_eq!(
        secret_reinstalled["install"]["lastTestOk"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["lastToolCount"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["toolManifestSha256"],
        Value::Null,
        "{secret_reinstalled}"
    );
    assert_eq!(
        secret_reinstalled["install"]["discoveredTools"],
        json!([]),
        "{secret_reinstalled}"
    );
    let rotated_key = secret_reinstalled["install"]["vaultRefs"]["API_TOKEN"]
        .as_str()
        .expect("rotated vaultRef")
        .strip_prefix("vault:")
        .expect("vault: prefix");
    let api_token_suffix = format!(
        ".{}",
        &af_desk_db::write::sha256_lower_hex(b"API_TOKEN")[..24]
    );
    assert!(
        rotated_key.starts_with("mcp.custom-unseen-gate.env.")
            && rotated_key.ends_with(&api_token_suffix),
        "{rotated_key}"
    );
    assert_eq!(
        vault.get_secret(rotated_key).as_deref().map(String::as_str),
        Some("token-v2")
    );
    for provider in SupportedProvider::ALL {
        let after_secret_change = maybe_prepare_external_mcp_installs_with_class_b_off(
            &db,
            &data_dir,
            Some(std::sync::Arc::clone(&vault)),
            ExternalMcpScope {
                provider,
                isolation: IsolationScope::Session,
                permission: full_perm,
                bot_id: None,
            },
            false,
        )
        .await;
        assert!(
            after_secret_change.is_none(),
            "secret rotation must require re-test for {}",
            provider.id()
        );
    }

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
