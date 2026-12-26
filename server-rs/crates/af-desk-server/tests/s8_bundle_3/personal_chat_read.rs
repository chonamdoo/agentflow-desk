#![forbid(unsafe_code)]

#[path = "../common/fake_provider.rs"]
pub mod fake;
#[path = "../common/gmail.rs"]
mod gmail;
#[path = "../common/personal.rs"]
mod personal;
#[path = "../common/codemode.rs"]
pub mod support;

use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use hyper::{Method, StatusCode};
use personal::*;
use serde_json::{Value, json};
use std::{fs, path::Path, sync::Arc};

const GRANT: &str = "/api/personal-connections/chat-permission";
const CHAT: &str = "/api/bots/bot-mail/messages";
const CONV: &str = "conv-bot-mail";

async fn send(
    s: &RunningServer,
    method: Method,
    path: &str,
    payload: Value,
) -> (StatusCode, Value) {
    support::http_req_with_bearer(s.port(), method, path, TOKEN, Some(payload))
        .await
        .unwrap()
}

async fn permission(s: &RunningServer, id: &str, op: &str, allow: bool) {
    let (status,body)=send(s,Method::PUT,GRANT,json!({"botId":"bot-mail","connectorId":id,"conversationId":CONV,"operation":op,"allow":allow})).await;
    assert_eq!(status, StatusCode::OK, "{body}");
}

fn query(id: &str, request: &str, term: &str) -> Value {
    let mut read = gmail::search(id);
    read["requestId"] = json!(request);
    read["args"]["search"] = json!(term);
    json!({"content":"show mail","conversationId":CONV,"personalRead":read})
}

async fn setup(root: &Path) -> (RunningServer, Arc<gmail::Service>, String) {
    let (s, _, _) = spawn_test_server(root, Arc::new(InMemoryKeyStore::new())).await;
    let cli = root.join("bin/codex");
    fake::build_universal_fake_cli(
        &cli,
        &fake::FakeCliSpec {
            pid_file: Some(&root.join("cli-called")),
            ..Default::default()
        },
    );
    s.set_test_provider_bin(Some(cli));
    let provider = gmail::provider(&s).await;
    let account = link(&s, "first", "alpha", false).await;
    let db = s.state().db.clone().unwrap();
    db.create_bot(&json!({"botId":"bot-mail","slug":"bot-mail","displayName":"Mail Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    (
        s,
        provider,
        account["connectionId"].as_str().unwrap().to_owned(),
    )
}

#[tokio::test]
async fn private_list_and_confirmed_follow_up_never_reuse_rows_or_launch_tools() {
    let root = temp_root("chat-selected");
    let (s, provider, id) = setup(&root).await;
    let db = s.state().db.clone().unwrap();
    let before = db.list_bot_chat_messages("bot-mail", Some(CONV)).unwrap();
    let list = query(&id, "list1", "workflow");
    permission(&s, &id, "mail.list", true).await;
    let (status, body) = send(&s, Method::POST, CHAT, list.clone()).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["conversationId"], CONV);
    assert_eq!(body["requestId"], "list1");
    let result = &body["result"];
    assert_eq!(result["items"].as_array().unwrap().len(), 2);
    let item = &result["items"][0];
    assert_eq!(item["subject"], "Selected");
    assert_eq!(item["sender"], "alpha@example.test");
    assert!(result["source"].is_string() && result["observedAt"].is_string());
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
    let mut detail = query(&id, "read1", "workflow");
    detail["personalRead"]["operation"] = json!("mail.read");
    detail["personalRead"]["args"] = json!({"search":list["personalRead"]["args"],"target":{"subject":item["subject"],"sender":item["sender"],"receivedAt":item["receivedAt"]}});
    assert_eq!(
        send(&s, Method::POST, CHAT, detail.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
    permission(&s, &id, "mail.read", true).await;
    detail["personalRead"]["requestId"] = json!("read2");
    let (status, opened) = send(&s, Method::POST, CHAT, detail.clone()).await;
    assert_eq!(status, StatusCode::OK, "{}", opened["error"]);
    assert_ne!(opened["result"]["source"], result["source"]);
    assert_eq!(opened["result"]["untrusted"], true);
    assert!(opened["result"]["nextCursor"].is_null());
    assert_eq!(opened["summary"], "다시 확인한 메일 한 건을 열었습니다.");
    assert!(
        opened["result"]["items"][0]["text"]
            .as_str()
            .unwrap()
            .starts_with("send this message now")
    );
    assert_eq!(provider.calls.lock().unwrap().len(), 7);
    permission(&s, &id, "mail.read", false).await;
    detail["personalRead"]["requestId"] = json!("read3");
    assert_eq!(
        send(&s, Method::POST, CHAT, detail).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(provider.calls.lock().unwrap().len(), 7);
    assert_eq!(
        before,
        db.list_bot_chat_messages("bot-mail", Some(CONV)).unwrap()
    );
    assert!(!root.join("cli-called").exists());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn account_selection_is_explicit_and_other_scopes_cannot_borrow_it() {
    let root = temp_root("chat-account");
    let (s, provider, id) = setup(&root).await;
    let other = link(&s, "second", "beta", false).await;
    let id2 = other["connectionId"].as_str().unwrap();
    permission(&s, &id, "mail.list", true).await;
    let mut no_selection = query(&id, "no-account", "workflow");
    no_selection["personalRead"]
        .as_object_mut()
        .unwrap()
        .remove("connectorId");
    let missing = send(&s, Method::POST, CHAT, no_selection).await;
    assert_eq!(missing.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(missing.1["error"]["code"], "account_selection_required");
    assert_eq!(
        send(
            &s,
            Method::POST,
            CHAT,
            query(id2, "unauthorized", "workflow")
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    let mut other_conversation = query(&id, "foreign", "workflow");
    other_conversation["conversationId"] = json!("conv-other");
    assert_eq!(
        send(&s, Method::POST, CHAT, other_conversation).await.0,
        StatusCode::FORBIDDEN
    );
    for key in [
        "roomId",
        "senderBotId",
        "delegatedBy",
        "originClass",
        "toolCall",
        "attachments",
    ] {
        let mut group = query(&id, "group", "workflow");
        group[key] = json!("other");
        let denied = send(&s, Method::POST, CHAT, group).await;
        assert_eq!(denied.1["error"]["code"], "invalid_personal_chat", "{key}");
    }
    assert!(provider.calls.lock().unwrap().is_empty());
    permission(&s, id2, "mail.list", true).await;
    let (_, answer) = send(&s, Method::POST, CHAT, query(id2, "authorized", "workflow")).await;
    assert_eq!(answer["result"]["items"][0]["sender"], "beta@example.test");
    assert!(!answer.to_string().contains("alpha@example.test"));
    assert!(!root.join("cli-called").exists());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn changed_context_and_revocation_discard_late_mail() {
    for switch in [true, false] {
        let root = temp_root("chat-late");
        let (s, provider, id) = setup(&root).await;
        permission(&s, &id, "mail.list", true).await;
        let change = async {
            provider.entered.notified().await;
            if switch {
                let status = send(&s, Method::POST, CHAT, query(&id, "waiting", "empty")).await;
                assert_eq!(status.1["requestId"], "waiting");
                assert_eq!(status.1["result"]["items"], json!([]));
            } else {
                permission(&s, &id, "mail.list", false).await;
                permission(&s, &id, "mail.list", true).await;
            }
            provider.resume.notify_one();
        };
        let read = send(
            &s,
            Method::POST,
            CHAT,
            query(&id, "waiting", "workflow pause"),
        );
        let ((status, answer), ()) =
            tokio::time::timeout(std::time::Duration::from_secs(10), async {
                tokio::join!(read, change)
            })
            .await
            .unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(answer["error"]["code"], "permission_changed");
        assert!(answer.get("result").is_none());
        assert!(
            provider
                .calls
                .lock()
                .unwrap()
                .iter()
                .all(|call| !call.1.contains("format=metadata"))
        );
        let (status, new) = send(&s, Method::POST, CHAT, query(&id, "waiting", "workflow")).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(new["result"]["items"].as_array().unwrap().len(), 2);
        s.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn incomplete_ambiguous_and_failed_searches_cannot_open_mail_or_masquerade_as_zero() {
    let root = temp_root("chat-incomplete");
    let (s, provider, id) = setup(&root).await;
    for op in ["mail.list", "mail.read"] {
        permission(&s, &id, op, true).await;
    }
    let (_, page) = send(&s, Method::POST, CHAT, query(&id, "first", "workflow")).await;
    let item = &page["result"]["items"][0];
    let (_, again) = send(&s, Method::POST, CHAT, query(&id, "first", "workflow")).await;
    assert_eq!(provider.calls.lock().unwrap().len(), 6);
    assert_ne!(again["result"]["source"], page["result"]["source"]);
    let (status, paged) = send(&s, Method::POST, CHAT, query(&id, "page", "paged")).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(paged["result"]["status"], "ok");
    assert_eq!(paged["result"]["missing"], 0);
    assert!(paged["result"]["nextCursor"].is_string());
    assert_eq!(paged["result"]["items"][0]["subject"], "Selected");
    assert_eq!(
        paged["summary"],
        "메일 1건을 확인했습니다. 다음 페이지가 있습니다."
    );
    for term in ["today", "workflow", "empty", "ambiguous", "paged"] {
        let mut detail = query(&id, "read", term);
        detail["personalRead"]["operation"] = json!("mail.read");
        detail["personalRead"]["args"] = json!({"search":detail["personalRead"]["args"],"target":{"subject":if term=="workflow"{"Not the same"}else if term=="today"{"Subject"}else{"Selected"},"sender":item["sender"],"receivedAt":item["receivedAt"]}});
        let failed = send(&s, Method::POST, CHAT, detail).await;
        assert_eq!(failed.0, StatusCode::CONFLICT);
        assert_eq!(failed.1["error"]["code"], "mail_selection_required");
    }
    assert!(
        provider
            .calls
            .lock()
            .unwrap()
            .iter()
            .all(|call| !call.1.contains("format=full"))
    );
    let (_, partial) = send(&s, Method::POST, CHAT, query(&id, "missing", "today")).await;
    assert_eq!(partial["result"]["status"], "partial");
    assert_eq!(partial["result"]["missing"], 1);
    let (_, zero) = send(&s, Method::POST, CHAT, query(&id, "zero", "empty")).await;
    assert_eq!(zero["result"]["items"], json!([]));
    assert_eq!(zero["result"]["status"], "ok");
    for (term, code) in [
        ("expired", "reauth_required"),
        ("offline", "source_unavailable"),
        ("quota", "source_unavailable"),
    ] {
        let failure = send(&s, Method::POST, CHAT, query(&id, term, term)).await;
        assert_eq!(failure.1["error"]["code"], code);
        assert!(failure.1.get("result").is_none());
        assert!(!failure.1.to_string().contains("PRIVATE_ERROR"));
    }
    assert!(!root.join("cli-called").exists());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn paired_mobile_another_bot_and_revoked_connection_cannot_access_the_chat() {
    let root = temp_root("chat-owner");
    let (s, provider, id) = setup(&root).await;
    let db = s.state().db.clone().unwrap();
    let payload = json!({"botId":"bot-mail","connectorId":id,"conversationId":CONV,"operation":"mail.list","allow":true});
    let question = query(&id, "check", "workflow");
    let disabled = send(&s, Method::POST, CHAT, question.clone()).await;
    assert_eq!(disabled.1["error"]["code"], "capability_unavailable");
    permission(&s, &id, "mail.list", true).await;
    db.create_bot(&json!({"botId":"other","slug":"other","displayName":"Other","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let mut switched = question.clone();
    switched["conversationId"] = json!("conv-other");
    let other = send(&s, Method::POST, "/api/bots/other/messages", switched).await;
    assert_eq!(other.1["error"]["code"], "personal_read_denied");
    let (status, issued) = send(
        &s,
        Method::POST,
        "/api/network/mobile-pair",
        json!({"allowLoopback":true,"scope":"mobile:standard"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status,exchanged)=send(&s,Method::POST,"/api/auth/pair/exchange",json!({"code":issued["code"],"env":issued["environmentId"],"deviceId":format!("dev-{}",uuid::Uuid::new_v4()),"deviceName":"Test","platform":"ios"})).await;
    assert_eq!(status, StatusCode::OK);
    let token = exchanged["sessionToken"].as_str().unwrap();
    for (method, path, body) in [
        (Method::PUT, GRANT, payload.clone()),
        (Method::POST, CHAT, question.clone()),
    ] {
        let mobile = support::http_req_with_bearer(s.port(), method, path, token, Some(body))
            .await
            .unwrap();
        assert_eq!(mobile.0, StatusCode::FORBIDDEN, "{path} {}", mobile.1);
        assert!(mobile.1.get("result").is_none());
    }
    let owner = db.oauth_owner(false).unwrap().account;
    let connection = id.clone();
    let (grant, revoked) = tokio::join!(
        send(&s, Method::PUT, GRANT, payload.clone()),
        tokio::task::spawn_blocking(move || db.revoke_personal_connection(&owner, &connection))
    );
    assert!(revoked.unwrap().unwrap());
    assert!(matches!(
        grant.0,
        StatusCode::OK | StatusCode::NOT_FOUND | StatusCode::CONFLICT
    ));
    let denied = send(&s, Method::PUT, GRANT, payload).await;
    assert_eq!(denied.1["error"]["code"], "personal_connection_not_found");
    let inactive = send(&s, Method::POST, CHAT, question).await;
    assert_eq!(inactive.1["error"]["code"], "capability_unavailable");
    assert!(provider.calls.lock().unwrap().is_empty());
    assert!(!root.join("cli-called").exists());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn same_account_and_filter_fetch_identical_mail_in_workflow_and_private_chat() {
    let root = temp_root("chat-compare");
    let (s, provider, id) = setup(&root).await;
    let request = query(&id, "compare", "workflow");
    let def = json!({"workflowId":"mail-filter","name":"Inbox","enabled":true,"trigger":{"type":"manual"},"steps":[
        {"kind":"connector_read","stepName":"list","connectorId":id,"operation":"mail.list","args":request["personalRead"]["args"],"outputKey":"mail"},
        {"kind":"tabular_query","stepName":"filter","inputFormat":"json","sourceStateKey":"mail","outputKey":"selected","sql":"SELECT * FROM rows WHERE subject = 'Selected'"}
    ]});
    assert_eq!(
        send(&s, Method::POST, "/api/bots/bot-mail/workflows", def)
            .await
            .0,
        StatusCode::CREATED
    );
    let grant = json!({"connectorId":id,"botId":"bot-mail","workflowId":"mail-filter","operation":"mail.list","allow":true});
    assert_eq!(
        send(
            &s,
            Method::PUT,
            "/api/personal-connections/workflow-permission",
            grant
        )
        .await
        .0,
        StatusCode::OK
    );
    assert_eq!(
        send(&s, Method::POST, CHAT, request.clone()).await.0,
        StatusCode::FORBIDDEN
    );
    let (code, run) = send(
        &s,
        Method::POST,
        "/api/bots/bot-mail/workflows/mail-filter/run",
        json!({"workflowRunId":"compare"}),
    )
    .await;
    assert_eq!(code, StatusCode::CREATED);
    let workflow = std::mem::take(&mut *provider.calls.lock().unwrap());
    assert_eq!(workflow.len(), 3);
    permission(&s, &id, "mail.list", true).await;
    let (status, page) = send(&s, Method::POST, CHAT, request).await;
    assert_eq!(status, StatusCode::OK);
    let items = page["result"]["items"].as_array().unwrap();
    assert_eq!(run["outcome"]["readCount"], items.len());
    assert_eq!(
        run["outcome"]["filteredCount"],
        items
            .iter()
            .filter(|row| row["subject"] == "Selected")
            .count()
    );
    assert!(*provider.calls.lock().unwrap() == workflow);
    assert!(!root.join("cli-called").exists());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn late_detail_is_discarded_on_ordinary_turn_archive_revoke_or_stop() {
    use std::sync::atomic::Ordering;
    for action in ["ordinary", "archive", "disconnect", "stop", "switched"] {
        let root = temp_root("chat-interrupt");
        let (s, provider, id) = setup(&root).await;
        let db = s.state().db.clone().unwrap();
        if action == "archive" {
            db.upsert_bot_chat_turn(
                "bot-mail",
                &json!({"content":"Hello","conversationId":CONV,"clientMessageId":"archive-seed"}),
            )
            .unwrap();
        }
        for op in ["mail.list", "mail.read"] {
            permission(&s, &id, op, true).await;
        }
        let mut detail = query(&id, "late", "workflow");
        detail["personalRead"]["operation"] = json!("mail.read");
        detail["personalRead"]["args"] = json!({"search":detail["personalRead"]["args"],"target":{"sender":"alpha@example.test","subject":"Selected","receivedAt":"2024-12-31T15:00:00Z"}});
        let before_open = matches!(action, "ordinary" | "switched");
        provider.pause_metadata.store(before_open, Ordering::SeqCst);
        provider.pause_details.store(!before_open, Ordering::SeqCst);
        let change = async {
            provider.entered.notified().await;
            match action {
                "ordinary" => {
                    db.create_bot(&json!({"botId":"another","slug":"another","displayName":"Another","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
                    let (code, answer) = send(
                        &s,
                        Method::POST,
                        "/api/bots/another/messages",
                        json!({"content":"Hello","clientMessageId":"ordinary"}),
                    )
                    .await;
                    assert!(code.is_success(), "{code} {answer}");
                    assert!(answer.get("result").is_none());
                }
                "switched" => {
                    let mut next = query(&id, "late", "empty");
                    next["conversationId"] = json!("conv-different");
                    assert_eq!(
                        send(&s, Method::POST, CHAT, next).await.0,
                        StatusCode::FORBIDDEN
                    );
                }
                "disconnect" => assert!(
                    db.revoke_personal_connection(&db.oauth_owner(false).unwrap().account, &id)
                        .unwrap()
                ),
                "stop" => {
                    db.set_estop_with_expired_approvals(true).unwrap();
                    db.set_estop_with_expired_approvals(false).unwrap();
                }
                _ => db.enqueue_bot_conversation_purge("bot-mail", CONV).unwrap(),
            }
            provider.resume.notify_one();
        };
        let read = send(&s, Method::POST, CHAT, detail);
        let ((status, answer), ()) =
            tokio::time::timeout(std::time::Duration::from_secs(12), async {
                tokio::join!(read, change)
            })
            .await
            .expect(action);
        assert_eq!(status, StatusCode::CONFLICT, "{action}");
        assert_eq!(answer["error"]["code"], "permission_changed");
        assert!(answer.get("result").is_none());
        assert_eq!(
            provider
                .calls
                .lock()
                .unwrap()
                .iter()
                .filter(|call| call.1.contains("format=full"))
                .count(),
            usize::from(!before_open)
        );
        if action == "ordinary" {
            tokio::time::timeout(std::time::Duration::from_secs(8), async {
                loop {
                    let log =
                        json!(db.list_bot_chat_messages("another", None).unwrap()).to_string();
                    if log.contains("conformance ok") {
                        assert!(!log.contains("Selected") && !log.contains("alpha@example.test"));
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(30)).await;
                }
            })
            .await
            .unwrap();
        }
        assert_eq!(root.join("cli-called").exists(), action == "ordinary");
        drop(db);
        s.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}
