#![forbid(unsafe_code)]

#[path = "../common/gmail.rs"]
pub mod gmail;
#[path = "../common/personal.rs"]
pub mod personal;
#[path = "../common/codemode.rs"]
pub mod support;

use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use hyper::{Method, StatusCode};
use personal::*;
use serde_json::{Value, json};
use std::{fs, sync::Arc};

const LIST: &str = "/api/personal-connections/management";
const ALIAS: &str = "/api/personal-connections/alias";
const GRANT: &str = "/api/personal-connections/chat-permission";

async fn request(
    s: &RunningServer,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    support::http_req_with_bearer(s.port(), method, path, TOKEN, body)
        .await
        .unwrap()
}

async fn list(s: &RunningServer) -> Value {
    let (status, page) = request(s, Method::GET, LIST, None).await;
    assert_eq!(status, StatusCode::OK);
    for text in [
        "MOCK_",
        "private-alpha",
        "private-bravo",
        "test-client",
        "access_token",
        "refresh_token",
        "subject",
        "clientSecret",
    ] {
        assert!(!page.to_string().contains(text));
    }
    page
}

fn find<'a>(page: &'a Value, id: &str) -> &'a Value {
    page["connections"]
        .as_array()
        .unwrap()
        .iter()
        .find(|item| item["connectionId"] == id)
        .unwrap()
}

#[tokio::test]
async fn management_without_read_access_is_owner_only_and_does_not_provision() {
    let root = temp_root("management-first");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let page = list(&s).await;
    assert_eq!(page["connections"], json!([]));
    assert_eq!(page["services"].as_array().unwrap().len(), 2);
    assert!(
        s.state()
            .db
            .clone()
            .unwrap()
            .personal_install_owner(false)
            .unwrap()
            .is_none()
    );
    for (method, path) in [
        (Method::POST, LIST),
        (Method::GET, ALIAS),
        (Method::GET, "/api/personal-connections/management/"),
        (Method::GET, "/api/personal-connections/mana%67ement"),
    ] {
        assert_eq!(
            request(&s, method, path, None).await.0,
            StatusCode::NOT_FOUND
        );
    }
    assert_eq!(
        request(&s, Method::GET, LIST, Some(json!({}))).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        support::http_req_with_bearer(s.port(), Method::GET, LIST, "not-a-session", None)
            .await
            .unwrap()
            .0,
        StatusCode::UNAUTHORIZED
    );
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn aliases_and_permissions_follow_only_the_selected_connection() {
    let root = temp_root("management-accounts");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let a = link(&s, "inbox", "private-alpha", false).await;
    let b = link(&s, "inbox", "private-bravo", false).await;
    let id = a["connectionId"].as_str().unwrap();
    let other = b["connectionId"].as_str().unwrap();
    let page = list(&s).await;
    let row = find(&page, id);
    assert_ne!(row["number"], find(&page, other)["number"]);
    assert_eq!(row["status"], "connected");
    assert_eq!(row["remembered"], false);
    assert_eq!(row["grants"], json!([]));
    let alias = json!({"connectionId":id,"version":row["version"],"alias":"  업무  "});
    for invalid in [
        json!("x\ny"),
        json!("가".repeat(41)),
        json!("\t"),
        json!("x\u{202e}y"),
        json!("a\u{200b}b"),
    ] {
        let mut bad = alias.clone();
        bad["alias"] = invalid;
        assert_eq!(
            request(&s, Method::PUT, ALIAS, Some(bad)).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert_eq!(
        request(&s, Method::PUT, ALIAS, Some(alias.clone())).await.0,
        StatusCode::OK
    );
    assert_eq!(
        request(&s, Method::PUT, ALIAS, Some(alias.clone())).await.0,
        StatusCode::CONFLICT
    );
    let page = list(&s).await;
    assert_eq!(find(&page, id)["alias"], "업무");
    assert!(find(&page, other)["alias"].is_null());
    let db = s.state().db.clone().unwrap();
    db.create_bot(&json!({"botId":"bot-view","slug":"bot-view","displayName":"View","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    for allow in [true, false, true] {
        let grant = json!({"botId":"bot-view","connectorId":id,"conversationId":"conv-bot-view","operation":"mail.list","allow":allow});
        assert_eq!(
            request(&s, Method::PUT, GRANT, Some(grant)).await.0,
            StatusCode::OK
        );
        let page = list(&s).await;
        let current = find(&page, id);
        assert_eq!(
            current["status"],
            if allow { "readable" } else { "connected" }
        );
        assert_eq!(
            current["grants"].as_array().unwrap().len(),
            usize::from(allow)
        );
        if allow {
            assert_eq!(current["grants"][0]["valid"], true);
        }
        assert_eq!(find(&page, other)["grants"], json!([]));
    }
    let path = format!("/api/personal-connections/revoke/{id}");
    assert_eq!(
        request(&s, Method::DELETE, &path, None).await.0,
        StatusCode::OK
    );
    assert_eq!(
        request(&s, Method::PUT, ALIAS, Some(alias)).await.0,
        StatusCode::NOT_FOUND
    );
    let new = link(&s, "inbox", "private-alpha", false).await;
    let next = new["connectionId"].as_str().unwrap();
    assert_ne!(id, next);
    let page = list(&s).await;
    assert!(!page.to_string().contains("업무"));
    assert_eq!(find(&page, next)["grants"], json!([]));
    assert_eq!(find(&page, other)["status"], "connected");
    assert!(provider.calls.lock().unwrap().is_empty());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn pending_cleanup_is_bound_to_the_retired_link_and_mobile_cannot_manage() {
    let root = temp_root("management-cleanup");
    let (s, vault, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let old = link(&s, "inbox", "private-alpha", false).await;
    let id = old["connectionId"].as_str().unwrap();
    let page = list(&s).await;
    let number = find(&page, id)["number"].clone();
    let (status, issued) = request(
        &s,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({"allowLoopback":true,"scope":"mobile:standard"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status,exchanged)=request(&s,Method::POST,"/api/auth/pair/exchange",Some(json!({"code":issued["code"],"env":issued["environmentId"],"deviceId":format!("dev-{}",uuid::Uuid::new_v4()),"deviceName":"Test","platform":"ios"}))).await;
    assert_eq!(status, StatusCode::OK);
    let token = exchanged["sessionToken"].as_str().unwrap();
    for (method, path, body) in [
        (Method::GET, LIST, None),
        (
            Method::PUT,
            ALIAS,
            Some(json!({"connectionId":id,"version":1,"alias":"mobile"})),
        ),
    ] {
        let (code, denied) = support::http_req_with_bearer(s.port(), method, path, token, body)
            .await
            .unwrap();
        assert_eq!(code, StatusCode::FORBIDDEN);
        assert!(denied.get("connections").is_none());
    }
    let db = s.state().db.clone().unwrap();
    let owner = db.oauth_owner(false).unwrap();
    assert!(db.revoke_personal_connection(&owner.account, id).unwrap());
    let replacement = link(&s, "inbox", "private-alpha", false).await;
    let new_id = replacement["connectionId"].as_str().unwrap();
    let page = list(&s).await;
    assert_eq!(
        find(&page, id),
        &json!({"connectionId":id,"status":"cleanup_pending"})
    );
    assert_ne!(find(&page, new_id)["number"], number);
    let key = format!("personal.{new_id}");
    assert!(vault.get_secret(&key).is_some());
    for _ in 0..2 {
        let path = format!("/api/personal-connections/revoke/{id}");
        assert_eq!(
            request(&s, Method::DELETE, &path, None).await.0,
            StatusCode::OK
        );
        assert!(vault.get_secret(&format!("personal.{id}")).is_none());
        assert!(vault.get_secret(&key).is_some());
        let page = list(&s).await;
        assert_eq!(page["connections"].as_array().unwrap().len(), 1);
        assert_eq!(find(&page, new_id)["status"], "connected");
    }
    assert!(provider.calls.lock().unwrap().is_empty());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn unauthorized_provider_state_is_scoped_and_never_survives_a_restart() {
    let root = temp_root("management-401");
    let keys = Arc::new(InMemoryKeyStore::new());
    let (s, _, _) = spawn_test_server(&root, keys.clone()).await;
    let provider = gmail::provider(&s).await;
    let mail = link(&s, "inbox", "private-alpha", true).await;
    let alt = link(&s, "inbox", "private-bravo", false).await;
    let id = mail["connectionId"].as_str().unwrap();
    let other = alt["connectionId"].as_str().unwrap();
    s.state().db.clone().unwrap().create_bot(&json!({"botId":"bot-view","slug":"bot-view","displayName":"View","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let grant = json!({"botId":"bot-view","connectorId":id,"conversationId":"conv-bot-view","operation":"mail.list","allow":true});
    assert_eq!(
        request(&s, Method::PUT, GRANT, Some(grant)).await.0,
        StatusCode::OK
    );
    let mut read = gmail::search(id);
    read["args"]["search"] = json!("expired");
    let body = json!({"conversationId":"conv-bot-view","content":"list","personalRead":read});
    let response = request(&s, Method::POST, "/api/bots/bot-view/messages", Some(body)).await;
    assert_eq!(response.1["error"]["code"], "reauth_required");
    let page = list(&s).await;
    assert_eq!(find(&page, id)["status"], "reauth_required");
    assert_eq!(find(&page, id)["providerStatus"], "reauth_required");
    assert_eq!(find(&page, other)["status"], "connected");
    assert_eq!(provider.calls.lock().unwrap().len(), 1);
    s.shutdown().await;
    let (s, _, _) = spawn_test_server(&root, keys).await;
    let page = list(&s).await;
    assert_eq!(find(&page, id)["providerStatus"], "unknown");
    assert_eq!(find(&page, other)["status"], "reauth_required");
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn alias_change_preserves_provider_401_reauth_required_and_refresh_behavior() {
    let root = temp_root("management-401-alias");
    let keys = Arc::new(InMemoryKeyStore::new());
    let (s, _, _) = spawn_test_server(&root, keys).await;
    let _provider = gmail::provider(&s).await;
    let mail = link(&s, "inbox", "private-alpha", true).await;
    let id = mail["connectionId"].as_str().unwrap();
    s.state().db.clone().unwrap().create_bot(&json!({"botId":"bot-alias","slug":"bot-alias","displayName":"Alias","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let grant = json!({"botId":"bot-alias","connectorId":id,"conversationId":"conv-bot-alias","operation":"mail.list","allow":true});
    assert_eq!(
        request(&s, Method::PUT, GRANT, Some(grant)).await.0,
        StatusCode::OK
    );
    let mut read = gmail::search(id);
    read["args"]["search"] = json!("expired");
    let body = json!({"conversationId":"conv-bot-alias","content":"list","personalRead":read});
    let response = request(&s, Method::POST, "/api/bots/bot-alias/messages", Some(body)).await;
    assert_eq!(response.1["error"]["code"], "reauth_required");
    let before = list(&s).await;
    let version = find(&before, id)["version"].as_i64().unwrap();
    assert_eq!(find(&before, id)["providerStatus"], "reauth_required");
    assert_eq!(find(&before, id)["status"], "reauth_required");
    let rename = json!({"connectionId":id,"version":version,"alias":"업무"});
    assert_eq!(
        request(&s, Method::PUT, ALIAS, Some(rename)).await.0,
        StatusCode::OK
    );
    let after = list(&s).await;
    assert_eq!(find(&after, id)["alias"], "업무");
    assert_eq!(find(&after, id)["version"].as_i64().unwrap(), version + 1);
    assert_eq!(find(&after, id)["providerStatus"], "reauth_required");
    assert_eq!(find(&after, id)["status"], "reauth_required");
    let (refresh_status, refresh_body) = request(
        &s,
        Method::POST,
        "/api/connectors/inbox/oauth/refresh",
        Some(json!({"connectionId":id})),
    )
    .await;
    assert_eq!(refresh_status, StatusCode::CONFLICT);
    assert_eq!(refresh_body["error"]["code"], "refresh_missing");
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
