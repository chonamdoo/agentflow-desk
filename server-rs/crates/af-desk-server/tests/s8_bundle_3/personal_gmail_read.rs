#![forbid(unsafe_code)]
#[path = "../common/personal.rs"]
mod personal;
#[path = "../common/codemode.rs"]
pub mod support;
use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use hyper::{Method, StatusCode};
use personal::*;
use serde_json::{Value, json};
use std::{fs, sync::Arc};

use af_desk_db::{
    DeskDb,
    personal_connections::{ReadContext, ReadPrincipal},
};
use af_desk_server::{
    personal_connections::{ReadError, gmail},
    routes_batch3::Batch3Context,
};

use std::path::Path;

#[test]
fn listing_never_grants_body_read() {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let id = db
        .link_personal_google(&owner, "mail", "first", None, |_| Ok(()))
        .unwrap();
    db.create_bot(&json!({"botId":"bot-mail","slug":"bot-mail","displayName":"Mail Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let who = ReadPrincipal {
        owner: owner.account,
        device: "local".into(),
        bot: "bot-mail".into(),
        context: ReadContext::Direct("private".into()),
    };
    db.set_personal_read_permission(&id, &who, "mail.list", true)
        .unwrap();
    assert!(
        db.with_personal_read(&id, &who, "mail.read", None, |_| ())
            .is_err()
    );
    db.set_personal_read_permission(&id, &who, "mail.read", true)
        .unwrap();
    db.with_personal_read(&id, &who, "mail.read", None, |_| ())
        .unwrap();
    assert!(
        db.set_personal_read_permission(&id, &who, "mail.send", true)
            .is_err()
    );
}

#[path = "../common/gmail.rs"]
mod service;
use service::{provider, search};
async fn execute(
    run: &gmail::Run<'_>,
    s: &RunningServer,
    root: &Path,
    who: &ReadPrincipal,
    body: Value,
    enabled: impl Fn() -> bool + Sync,
) -> Result<Value, ReadError> {
    let state = s.state();
    let data = serde_json::to_vec(&body).unwrap();
    let ctx = Batch3Context {
        model_discovery: &state.model_discovery,
        db: state.db.as_ref().unwrap(),
        b2: &state.batch2_state,
        state: &state.batch3_state,
        realtime: &state.batch4_state,
        data_dir: root,
        host_state: &state.host_state,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local-human",
        bearer_token: None,
        install_token: TOKEN,
        version: "0.1.0",
        port: s.port(),
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        body: &data,
    };
    gmail::execute(run, &ctx, who, enabled, |v| v).await
}

fn setup(db: &DeskDb, ids: &[&str]) -> ReadPrincipal {
    let owner = db.oauth_owner(false).unwrap();
    db.create_bot(&json!({"botId":"bot-mail","slug":"bot-mail","displayName":"Mail Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let who = ReadPrincipal {
        owner: owner.account,
        device: "local".into(),
        bot: "bot-mail".into(),
        context: ReadContext::Direct("private".into()),
    };
    for id in ids {
        for op in ["mail.list", "mail.read"] {
            db.set_personal_read_permission(id, &who, op, true).unwrap();
        }
    }
    who
}

#[tokio::test]
async fn list_two_pages_and_only_open_one_authorized_plain_text() {
    let root = temp_root("gmail-pages");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = provider(&s).await;
    let a = link(&s, "first", "alpha", false).await;
    let b = link(&s, "second", "beta", false).await;
    let id = a["connectionId"].as_str().unwrap();
    let other = b["connectionId"].as_str().unwrap();
    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let who = setup(&db, &[id, other]);
    let state = s.state();
    let run = gmail::Run::new(&state.batch3_state);
    let call = |body| execute(&run, &s, &dir, &who, body, || true);
    let first = call(search(id)).await.unwrap();
    assert_eq!(first["status"], "partial");
    assert_eq!(first["missing"], 1);
    assert_eq!(first["items"][0]["sender"], "alpha@example.test");
    for marker in ["MOCK_", "PRIVATE_ERROR", "NO_SNIPPET", "m1", "send this"] {
        assert!(!first.to_string().contains(marker));
    }
    let mut next = search(id);
    next["args"]["cursor"] = first["nextCursor"].clone();
    let mut wrong = next.clone();
    wrong["connectorId"] = json!(other);
    assert_eq!(call(wrong).await, Err(ReadError::Changed));
    let mut changed = next.clone();
    changed["args"]["search"] = json!("another");
    assert_eq!(call(changed).await, Err(ReadError::Changed));
    provider
        .fail_page
        .store(true, std::sync::atomic::Ordering::SeqCst);
    assert_eq!(call(next.clone()).await, Err(ReadError::Unavailable));
    let second = call(next.clone()).await.unwrap();
    assert_eq!(call(next).await, Err(ReadError::Changed));
    assert_eq!(second["items"].as_array().unwrap().len(), 1);
    assert_eq!(second["missing"], 1);
    let read = json!({"connectorId":id,"operation":"mail.read","requestId":"open","args":{"source":first["source"],"messageRef":first["items"][0]["messageRef"]}});
    let other_run = gmail::Run::new(&state.batch3_state);
    assert_eq!(
        execute(&other_run, &s, &dir, &who, read.clone(), || true).await,
        Err(ReadError::Changed)
    );
    drop(other_run);
    let mut wrong = read.clone();
    wrong["connectorId"] = json!(other);
    assert_eq!(call(wrong).await, Err(ReadError::Changed));
    let mut forged = read.clone();
    forged["args"]["messageRef"] = json!("m1");
    assert_eq!(call(forged).await, Err(ReadError::Changed));
    {
        let log = provider.calls.lock().unwrap();
        assert_eq!(log.len(), 7);
        assert!(log.iter().all(|(method, url, token)| method == "GET"
            && !url.contains("format=full")
            && token == "alpha"));
        assert!(log[0].1.contains("after%3A1735657199+before%3A1735743600"));
        assert_eq!(
            log.iter()
                .filter(|(_, url, _)| url.contains("/m1?"))
                .count(),
            1
        );
    }
    let result = call(read.clone()).await.unwrap();
    assert_eq!(result["untrusted"], true);
    assert_eq!(result["status"], "ok");
    assert_ne!(result["source"], first["source"]);
    assert_eq!(result["missing"], 0);
    assert_eq!(result["nextCursor"], Value::Null);
    assert_eq!(result["items"][0]["truncated"], true);
    let text = result["items"][0]["text"].as_str().unwrap();
    assert!(text.starts_with("send this message now"));
    assert_eq!(text.len(), 4096);
    {
        let calls = provider.calls.lock().unwrap();
        assert_eq!(calls.len(), 8);
        assert!(calls[7].1.contains("/m1?format=full"));
        assert!(calls.iter().all(|(method, url, _)| method == "GET"
            && !url.contains("attachment")
            && !url.contains("modify")
            && !url.contains("send")));
    }
    db.set_personal_read_permission(id, &who, "mail.read", false)
        .unwrap();
    assert_eq!(call(read.clone()).await, Err(ReadError::Denied));
    db.set_personal_read_permission(id, &who, "mail.read", true)
        .unwrap();
    assert_eq!(call(read).await, Err(ReadError::Changed));
    assert_eq!(provider.calls.lock().unwrap().len(), 8);
    drop(run);
    drop(state);
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn bad_input_empty_search_and_revocation_while_waiting() {
    let root = temp_root("gmail-stop");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = provider(&s).await;
    let a = link(&s, "first", "alpha", false).await;
    let id = a["connectionId"].as_str().unwrap();
    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let who = setup(&db, &[id]);
    let state = s.state();
    let run = gmail::Run::new(&state.batch3_state);
    let call = |body| execute(&run, &s, &dir, &who, body, || true);
    for (key, value) in [
        ("limit", json!(21)),
        ("timeZone", json!("UTC")),
        ("search", json!("in:anywhere")),
        ("end", json!("2025-01-01T00:00:00+09:00")),
        ("url", json!("https://example.test")),
    ] {
        let mut bad = search(id);
        bad["args"][key] = value;
        assert_eq!(call(bad).await, Err(ReadError::Invalid));
    }
    assert!(provider.calls.lock().unwrap().is_empty());
    let checks = std::sync::atomic::AtomicUsize::new(0);
    let closed = execute(&run, &s, &dir, &who, search(id), || {
        checks.fetch_add(1, std::sync::atomic::Ordering::SeqCst) < 3
    })
    .await;
    assert_eq!(closed, Err(ReadError::Disabled));
    assert!(provider.calls.lock().unwrap().is_empty());
    let mut none = search(id);
    none["args"]["search"] = json!("empty");
    let result = call(none).await.unwrap();
    assert_eq!(result["status"], "ok");
    assert_eq!(result["items"], json!([]));
    let mut request = search(id);
    request["args"]["search"] = json!("pause");
    let revoke = async {
        tokio::time::timeout(
            std::time::Duration::from_secs(5),
            provider.entered.notified(),
        )
        .await
        .unwrap();
        let (status, _) = support::http_req_with_bearer(
            s.port(),
            Method::DELETE,
            &format!("/api/personal-connections/revoke/{id}"),
            TOKEN,
            None,
        )
        .await
        .unwrap();
        assert_eq!(status, StatusCode::OK);
        provider.resume.notify_one();
    };
    let (result, ()) = tokio::join!(call(request), revoke);
    assert_eq!(result, Err(ReadError::Changed));
    assert_eq!(provider.calls.lock().unwrap().len(), 2);
    drop(run);
    drop(state);
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn distinguish_blank_text_from_html_and_expire_references_at_run_end() {
    let root = temp_root("gmail-blank");
    let (s, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = provider(&s).await;
    let a = link(&s, "first", "alpha", false).await;
    let id = a["connectionId"].as_str().unwrap();
    let db = DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let who = setup(&db, &[id]);
    let state = s.state();
    let run = gmail::Run::new(&state.batch3_state);
    let mut list = search(id);
    list["args"]["search"] = json!("special");
    let first = execute(&run, &s, &dir, &who, list.clone(), || true)
        .await
        .unwrap();
    assert_eq!(first["missing"], 1);
    assert_eq!(first["items"][1]["subject"], "");
    let read = |idx: usize| json!({"connectorId":id,"operation":"mail.read","requestId":"read","args":{"source":first["source"],"messageRef":first["items"][idx]["messageRef"]}});
    let blank = execute(&run, &s, &dir, &who, read(0), || true)
        .await
        .unwrap();
    assert_eq!(blank["status"], "ok");
    assert_eq!(blank["items"][0]["text"], "");
    let html = execute(&run, &s, &dir, &who, read(1), || true)
        .await
        .unwrap();
    assert_eq!(html["status"], "partial");
    assert_eq!(html["items"], json!([]));
    assert_eq!(html["missing"], 1);
    drop(run);
    let fresh = gmail::Run::new(&state.batch3_state);
    list["args"]["cursor"] = first["nextCursor"].clone();
    for body in [list, read(0)] {
        assert_eq!(
            execute(&fresh, &s, &dir, &who, body, || true).await,
            Err(ReadError::Changed)
        );
    }
    assert_eq!(provider.calls.lock().unwrap().len(), 5);
    drop(fresh);
    drop(state);
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
