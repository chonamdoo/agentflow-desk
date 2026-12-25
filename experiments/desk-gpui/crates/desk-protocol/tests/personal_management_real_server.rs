use std::io::{BufRead, BufReader, Write};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};

use desk_protocol::{
    DeskClient, DeskConfig, PersonalGrantKey, PersonalOAuthCompleteResponse, PersonalRequestGuard,
    accept_verified_personal_response, personal_connection_is_current, personal_error_reason,
};
use serde_json::{Value, json};
use url::Url;

struct ChildDropGuard(Option<Child>);

impl Drop for ChildDropGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .expect("repo root")
}

#[tokio::test]
async fn mac_personal_management_real_server_journey() {
    let root = repo_root();
    let status = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "--manifest-path",
            "server-rs/Cargo.toml",
            "-p",
            "af-desk-server",
            "--features",
            "test-support",
            "--example",
            "personal_journey",
        ])
        .current_dir(&root)
        .status()
        .expect("build personal_journey");
    assert!(status.success(), "personal_journey build failed");
    let example_bin = std::env::var_os("CARGO_TARGET_DIR")
        .map_or_else(|| root.join("server-rs/target"), std::path::PathBuf::from)
        .join("debug/examples/personal_journey");

    let mut child_guard = ChildDropGuard(Some(
        Command::new(&example_bin)
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn personal_journey"),
    ));
    let child = child_guard.0.as_mut().expect("child");

    let mut stdin = child.stdin.take().expect("stdin");
    let stdout = child.stdout.take().expect("stdout");
    let (line_tx, mut line_rx) = tokio::sync::mpsc::unbounded_channel::<String>();
    std::thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let _ = line_tx.send(line);
        }
    });

    let ready_line = loop {
        let line = line_rx.recv().await.expect("PERSONAL_READY line");
        if let Some(json_str) = line.strip_prefix("PERSONAL_READY ") {
            break serde_json::from_str::<Value>(json_str).expect("parse ready json");
        }
    };
    let url = ready_line["url"].as_str().expect("url").to_string();
    let token = ready_line["token"].as_str().expect("token").to_string();
    let cfg = DeskConfig::new(&url, token.clone()).expect("DeskConfig");
    let client = DeskClient::new(cfg).expect("DeskClient");

    let http = reqwest::Client::new();
    let setup_resp = http
        .post(format!("{url}/api/setup/complete"))
        .bearer_auth(&token)
        .json(&json!({}))
        .send()
        .await
        .expect("setup complete");
    assert!(setup_resp.status().is_success());

    let bot_resp = http
        .post(format!("{url}/api/bots"))
        .bearer_auth(&token)
        .json(&json!({
            "slug": "mac-personal-reader",
            "displayName": "Mac Personal Reader",
            "role": "editor",
        }))
        .send()
        .await
        .expect("create bot");
    assert_eq!(bot_resp.status(), reqwest::StatusCode::CREATED);
    let bot_json: Value = bot_resp.json().await.expect("bot json");
    let bot_id = bot_json["bot"]["botId"]
        .as_str()
        .expect("botId")
        .to_string();

    let initial = client
        .get_personal_management()
        .await
        .expect("initial management");
    assert!(initial.connections.is_empty());
    let gmail_svc = initial
        .services
        .iter()
        .find(|s| s.kind == "gmail")
        .expect("gmail service")
        .clone();

    let link_account = |code: String| {
        let client = client.clone();
        let http = http.clone();
        let scopes = gmail_svc.scopes.clone();
        async move {
            let start = client
                .start_personal_oauth("gmail", Some("test-client"), false, &scopes)
                .await
                .expect("start oauth");
            let auth_url = Url::parse(&start.authorize_url).expect("authorize url");
            let redirect = auth_url
                .query_pairs()
                .find(|(k, _)| k == "redirect_uri")
                .map(|(_, v)| v.into_owned())
                .expect("redirect_uri");
            let mut cb = Url::parse(&redirect).expect("callback url");
            assert_eq!(cb.host_str(), Some("127.0.0.1"));
            cb.query_pairs_mut()
                .append_pair("state", &start.state)
                .append_pair("code", &code);
            let cb_resp = http.get(cb.as_str()).send().await.expect("callback");
            assert_eq!(cb_resp.status(), reqwest::StatusCode::OK);
            client
                .complete_personal_oauth("gmail", &start.state, &start.session)
                .await
        }
    };

    let cancelled_start = client
        .start_personal_oauth("gmail", Some("test-client"), false, &gmail_svc.scopes)
        .await
        .expect("start before cancel");
    client
        .cancel_personal_oauth("gmail", &cancelled_start.state, &cancelled_start.session)
        .await
        .expect("cancel oauth login");

    let first_id = match link_account("private-alpha".to_string())
        .await
        .expect("link alpha")
    {
        PersonalOAuthCompleteResponse::Linked { connection_id, .. } => connection_id,
        other => panic!("expected linked, got {other:?}"),
    };

    let dup_err = link_account("private-alpha".to_string())
        .await
        .expect_err("duplicate login must fail");
    assert_eq!(personal_error_reason(&dup_err), "permission_changed");
    let after_dup = client.get_personal_management().await.expect("after dup");
    assert_eq!(after_dup.connections.len(), 1);

    let second_id = match link_account("private-beta".to_string())
        .await
        .expect("link beta")
    {
        PersonalOAuthCompleteResponse::Linked { connection_id, .. } => connection_id,
        other => panic!("expected linked beta, got {other:?}"),
    };

    let page = client.get_personal_management().await.expect("page");
    let first = page
        .connections
        .iter()
        .find_map(|r| r.as_active().filter(|c| c.connection_id == first_id))
        .expect("first connection")
        .clone();
    assert_eq!(first.number, 1);

    assert!(
        client
            .set_personal_alias(&first.connection_id, first.version, "bad\nalias")
            .await
            .is_err()
    );
    client
        .set_personal_alias(&first.connection_id, first.version, "업무")
        .await
        .expect("set alias");
    let page = client.get_personal_management().await.expect("after alias");
    let first = page
        .connections
        .iter()
        .find_map(|r| r.as_active().filter(|c| c.connection_id == first_id))
        .expect("first after alias")
        .clone();
    assert_eq!(first.alias.as_deref(), Some("업무"));

    let bots = client.list_active_personal_bots().await.expect("bots");
    assert!(bots.iter().any(|b| b.bot_id == bot_id));
    let conv_id = client
        .resolve_personal_direct_conversation(&bot_id)
        .await
        .expect("conversation id");
    let grant = PersonalGrantKey {
        bot_id: bot_id.clone(),
        context_kind: "direct".to_string(),
        context_id: conv_id.clone(),
        operation: "mail.list".to_string(),
    };
    client
        .set_personal_permission(&first.connection_id, &grant, true)
        .await
        .expect("grant mail.list");

    let page = client.get_personal_management().await.expect("after grant");
    let first = page
        .connections
        .iter()
        .find_map(|r| r.as_active().filter(|c| c.connection_id == first_id))
        .expect("first after grant")
        .clone();
    assert_eq!(first.status, "readable");

    let query = |term: &str| {
        json!({
            "start": "2025-01-01T00:00:00+09:00",
            "end": "2025-01-02T00:00:00+09:00",
            "timeZone": "Asia/Seoul",
            "mailbox": "INBOX",
            "limit": 10,
            "search": term,
        })
    };

    let empty = client
        .execute_personal_chat_read(
            &bot_id,
            &conv_id,
            &first_id,
            "mail.list",
            "req-empty",
            query("empty"),
        )
        .await
        .expect("empty read");
    assert_eq!(empty.result.status, "ok");
    assert!(empty.result.items.is_empty());

    let paged = client
        .execute_personal_chat_read(
            &bot_id,
            &conv_id,
            &first_id,
            "mail.list",
            "req-paged",
            query("paged"),
        )
        .await
        .expect("paged read");
    assert!(paged.result.next_cursor.is_some());

    let found = client
        .execute_personal_chat_read(
            &bot_id,
            &conv_id,
            &first_id,
            "mail.list",
            "req-wf",
            query("workflow"),
        )
        .await
        .expect("workflow read");
    assert!(!found.result.items.is_empty());
    let fresh = client.get_personal_management().await.expect("reverify");
    assert!(personal_connection_is_current(&fresh, &first, Some(&grant)));

    let mut guard = PersonalRequestGuard::default();
    let req_ticket = guard.advance();
    let client_late = client.clone();
    let bot_late = bot_id.clone();
    let conv_late = conv_id.clone();
    let first_late = first_id.clone();
    let late_handle = tokio::spawn(async move {
        client_late
            .execute_personal_chat_read(
                &bot_late,
                &conv_late,
                &first_late,
                "mail.list",
                "req-late-aba",
                json!({
                    "start": "2025-01-01T00:00:00+09:00",
                    "end": "2025-01-02T00:00:00+09:00",
                    "timeZone": "Asia/Seoul",
                    "mailbox": "INBOX",
                    "limit": 10,
                    "search": "pause workflow",
                }),
            )
            .await
    });
    loop {
        let line = line_rx.recv().await.expect("PERSONAL_PAUSED line");
        if line.trim() == "PERSONAL_PAUSED" {
            break;
        }
    }
    let _switch_to_b = guard.advance();
    let _switch_back_to_a = guard.advance();
    writeln!(stdin, "resume").expect("write resume");
    stdin.flush().expect("flush resume");
    let late_result = late_handle.await.expect("join late");
    assert!(late_result.is_ok());
    let fresh_after_late = client.get_personal_management().await.expect("after late");
    assert!(!accept_verified_personal_response(
        &guard,
        req_ticket,
        &fresh_after_late,
        &first,
        &grant,
    ));

    let expired_err = client
        .execute_personal_chat_read(
            &bot_id,
            &conv_id,
            &first_id,
            "mail.list",
            "req-exp",
            query("expired"),
        )
        .await
        .expect_err("expired must fail");
    assert_eq!(personal_error_reason(&expired_err), "reauth_required");
    let after_exp = client.get_personal_management().await.expect("after exp");
    let exp_conn = after_exp
        .connections
        .iter()
        .find_map(|r| r.as_active().filter(|c| c.connection_id == first_id))
        .expect("exp conn")
        .clone();
    assert_eq!(exp_conn.provider_status, "reauth_required");
    assert_eq!(exp_conn.status, "reauth_required");
    assert!(!personal_connection_is_current(
        &after_exp,
        &first,
        Some(&grant)
    ));

    client
        .set_personal_alias(&exp_conn.connection_id, exp_conn.version, "재인증대기")
        .await
        .expect("alias after 401");
    let after_alias_401 = client
        .get_personal_management()
        .await
        .expect("after alias 401");
    let conn_401 = after_alias_401
        .connections
        .iter()
        .find_map(|r| r.as_active().filter(|c| c.connection_id == first_id))
        .expect("conn 401");
    assert_eq!(conn_401.provider_status, "reauth_required");
    assert_eq!(conn_401.status, "reauth_required");

    client
        .unlink_personal_connection(&first_id)
        .await
        .expect("unlink first");
    client
        .unlink_personal_connection(&second_id)
        .await
        .expect("unlink second");
    let final_page = client.get_personal_management().await.expect("final page");
    assert!(final_page.connections.is_empty());

    drop(stdin);
    if let Some(mut child) = child_guard.0.take() {
        let _ = child.wait();
    }
}
