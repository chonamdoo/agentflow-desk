use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call, item};

const LOCAL: SupportedProvider = SupportedProvider::SyntheticLocal;
const WITH_LOGIN: SupportedProvider = SupportedProvider::Synthetic;
const NO_LOGIN_COMMAND: &str = "Synthetic Local runs without a login command";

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
        "specWithoutSecrets": {"type": "stdio", "command": "echo", "args": ["ok"]},
        "targetProviders": [LOCAL.id()],
        "targetBotIds": []
    }))
    .expect("install mcp");
    db.record_mcp_install_test_result(
        "ext-local",
        true,
        None,
        Some(&"b".repeat(64)),
        &[json!({"name": "ping_ext", "description": "Ping"})],
    )
    .expect("mark mcp tested");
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
