#![forbid(unsafe_code)]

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
use std::{fs, sync::Arc};

const GRANT: &str = "/api/personal-connections/workflow-permission";
const RUN: &str = "/api/bots/bot-mail/workflows/mail-filter/run";

async fn send(
    server: &RunningServer,
    method: Method,
    path: &str,
    body: Value,
) -> (StatusCode, Value) {
    support::http_req_with_bearer(server.port(), method, path, TOKEN, Some(body))
        .await
        .unwrap()
}

fn permission(id: &str, allow: bool) -> Value {
    json!({"connectorId":id,"botId":"bot-mail","workflowId":"mail-filter","operation":"mail.list","allow":allow})
}

async fn setup(s: &RunningServer, term: &str, remember: bool) -> String {
    let target = link(s, "first", "alpha", remember).await;
    let id = target["connectionId"].as_str().unwrap();
    let db = s.state().db.clone().unwrap();
    db.create_bot(&json!({"botId":"bot-mail","slug":"bot-mail","displayName":"Mail Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let mut args = gmail::search(id)["args"].clone();
    args["search"] = json!(term);
    let def = json!({"workflowId":"mail-filter","name":"Inbox","enabled":true,"trigger":{"type":"manual"},"steps":[
        {"kind":"connector_read","stepName":"list","connectorId":id,"operation":"mail.list","args":args,"outputKey":"mail"},
        {"kind":"tabular_query","stepName":"filter","inputFormat":"json","sourceStateKey":"mail","outputKey":"selected","sql":"SELECT * FROM rows WHERE subject = 'Selected'"}
    ]});
    let (status, reply) = send(s, Method::POST, "/api/bots/bot-mail/workflows", def).await;
    assert_eq!(status, StatusCode::CREATED, "{reply}");
    assert_eq!(reply["workflow"]["workflowId"], "mail-filter");
    id.into()
}

#[tokio::test]
async fn only_approved_read_and_filter_can_complete_without_persisting_mail() {
    let root = temp_root("workflow");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let id = setup(&s, "workflow", false).await;
    let run = json!({"workflowRunId":"run-pa05"});
    let denied = send(&s, Method::POST, RUN, run.clone()).await;
    assert_eq!(denied.0, StatusCode::SERVICE_UNAVAILABLE, "{}", denied.1);
    assert_eq!(
        denied.1["error"]["capability"],
        "personal_assist.connector_read"
    );
    assert_eq!(denied.1["error"]["reason"], "disabled");
    assert!(provider.calls.lock().unwrap().is_empty());
    let mut wrong = permission(&id, true);
    wrong["operation"] = json!("mail.send");
    let wrong = send(&s, Method::PUT, GRANT, wrong).await;
    assert_eq!(wrong.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(wrong.1["error"]["code"], "unsupported_personal_workflow");
    let allowed = send(&s, Method::PUT, GRANT, permission(&id, true)).await;
    assert_eq!(allowed.0, StatusCode::OK, "{}", allowed.1);
    let (code, response) = send(&s, Method::POST, RUN, run.clone()).await;
    assert_eq!(code, StatusCode::CREATED, "{response}");
    assert_eq!(response["workflowRun"]["status"], "SUCCEEDED");
    assert_eq!(response["outcome"]["readCount"], 2);
    assert_eq!(response["outcome"]["filteredCount"], 1);
    assert_eq!(response["outcome"]["untrusted"], true);
    let db = s.state().db.clone().unwrap();
    let steps = db.list_workflow_steps("run-pa05").unwrap();
    for marker in [
        "alpha@example.test",
        "NO_SNIPPET",
        "MOCK_",
        "Private subject",
    ] {
        assert!(!format!("{steps} {response}").contains(marker));
    }
    let duplicate = send(&s, Method::POST, RUN, run).await;
    assert_eq!(duplicate.0, StatusCode::CONFLICT);
    assert_eq!(duplicate.1["error"]["code"], "workflow_run_exists");
    assert_eq!(provider.calls.lock().unwrap().len(), 3);
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn late_result_cannot_advance_after_revocation_or_stop() {
    for action in ["regrant", "stop", "cancel", "edit", "host"] {
        let root = temp_root("workflow-stop");
        let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
        let provider = gmail::provider(&s).await;
        let id = setup(&s, "workflow pause", false).await;
        let db = s.state().db.clone().unwrap();
        assert_eq!(
            send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
            StatusCode::OK
        );
        let change = async {
            provider.entered.notified().await;
            if action == "host" {
                move_to_remote(&db);
                assert_eq!(capability(&s).await, "unavailable");
            } else if action == "cancel" {
                db.cancel_workflow_run("late").unwrap();
            } else if action == "edit" {
                db.update_bot_workflow_definition(
                    "bot-mail",
                    "mail-filter",
                    &json!({"name":"Changed"}),
                )
                .unwrap();
            } else if action == "stop" {
                db.set_estop_with_expired_approvals(true).unwrap();
                db.set_estop_with_expired_approvals(false).unwrap();
            } else {
                for allow in [false, true] {
                    assert_eq!(
                        send(&s, Method::PUT, GRANT, permission(&id, allow)).await.0,
                        StatusCode::OK
                    );
                }
            }
            provider.resume.notify_one();
        };
        let read = send(&s, Method::POST, RUN, json!({"workflowRunId":"late"}));
        let ((status, _), ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(read, change)
        })
        .await
        .unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        let result = db.list_workflow_steps("late").unwrap();
        assert_eq!(result["steps"], json!([]));
        assert_eq!(result["workflowRun"]["completedSteps"], 0);
        assert_eq!(provider.calls.lock().unwrap().len(), 1);
        drop(db);
        s.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}

#[tokio::test]
async fn changing_definition_requires_explicit_new_permission() {
    let root = temp_root("workflow-edit");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let id = setup(&s, "workflow", false).await;
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
        StatusCode::OK
    );
    let direct = send(
        &s,
        Method::POST,
        "/api/personal-connections/read",
        gmail::search(&id),
    )
    .await;
    assert_eq!(direct.0, StatusCode::FORBIDDEN);
    assert_eq!(direct.1["error"]["code"], "personal_read_denied");
    let path = RUN.strip_suffix("/run").unwrap();
    let updated = send(&s, Method::PATCH, path, json!({"name":"Updated"})).await;
    assert_eq!(updated.0, StatusCode::OK, "{}", updated.1);
    assert_eq!(
        send(&s, Method::POST, RUN, json!({})).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(provider.calls.lock().unwrap().is_empty());
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, false)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(
            &s,
            Method::POST,
            "/api/personal-connections/read",
            gmail::search(&id)
        )
        .await
        .0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn startup_fences_old_reply_before_claim_and_recovery_commits_once() {
    for renew in [false, true] {
        let root = temp_root("workflow-recover");
        let keys = Arc::new(InMemoryKeyStore::new());
        let (s, _, _) = spawn_test_server(&root, keys.clone()).await;
        let service = gmail::provider(&s).await;
        let id = setup(&s, "workflow pause", true).await;
        let db = s.state().db.clone().unwrap();
        assert_eq!(
            send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
            StatusCode::OK
        );
        let run = json!({"workflowRunId":"resume"});
        let interrupt = async {
            service.entered.notified().await;
            assert_eq!(
                send(&s, Method::POST, RUN, run.clone()).await.0,
                StatusCode::CONFLICT
            );
            db.start_personal_workflow_server().unwrap();
            service.resume.notify_one();
        };
        let read = send(&s, Method::POST, RUN, run.clone());
        let ((status, _), ()) = tokio::time::timeout(std::time::Duration::from_secs(10), async {
            tokio::join!(read, interrupt)
        })
        .await
        .unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        let pending = db.list_workflow_steps("resume").unwrap();
        assert_eq!(pending["steps"], json!([]));
        assert_eq!(pending["workflowRun"]["status"], "PENDING");
        assert_eq!(service.calls.lock().unwrap().len(), 1);
        drop(db);
        s.shutdown().await;
        let (again, _, _) = spawn_test_server(&root, keys).await;
        let mock = gmail::provider(&again).await;
        if renew {
            for allow in [false, true] {
                assert_eq!(
                    send(&again, Method::PUT, GRANT, permission(&id, allow))
                        .await
                        .0,
                    StatusCode::OK
                );
            }
            assert_eq!(
                send(&again, Method::POST, RUN, run).await.0,
                StatusCode::CONFLICT
            );
            assert!(mock.calls.lock().unwrap().is_empty());
        } else {
            mock.resume.notify_one();
            let (first, second) = tokio::join!(
                send(&again, Method::POST, RUN, run.clone()),
                send(&again, Method::POST, RUN, run)
            );
            let mut statuses = [first.0, second.0];
            statuses.sort();
            assert_eq!(
                statuses,
                [StatusCode::CREATED, StatusCode::CONFLICT],
                "{first:?} {second:?}"
            );
            let result = again
                .state()
                .db
                .as_ref()
                .unwrap()
                .list_workflow_steps("resume")
                .unwrap();
            assert_eq!(result["steps"].as_array().unwrap().len(), 2);
            assert_eq!(result["workflowRun"]["status"], "SUCCEEDED");
            assert_eq!(result["workflowRun"]["stateJson"], "{}");
            assert_eq!(mock.calls.lock().unwrap().len(), 3);
        }
        again.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}

async fn capability(s: &RunningServer) -> Value {
    let (status, v) =
        support::http_req_with_bearer(s.port(), Method::GET, "/api/snapshot", TOKEN, None)
            .await
            .unwrap();
    assert_eq!(status, StatusCode::OK);
    v["capabilities"]["items"]["personal_assist.connector_read"]["state"].clone()
}

#[tokio::test]
async fn stored_legacy_definitions_and_other_scopes_do_not_inherit_approval() {
    let root = temp_root("workflow-legacy");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let id = setup(&s, "workflow", false).await;
    let db = s.state().db.clone().unwrap();
    assert_eq!(capability(&s).await, "unavailable");
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
        StatusCode::OK
    );
    assert_eq!(capability(&s).await, "available");
    let source = db
        .get_bot_workflow_definition("bot-mail", "mail-filter")
        .unwrap();
    let mut steps = source["definition"]["steps"].clone();
    db.create_bot_workflow_definition(
        "bot-mail",
        &json!({"workflowId":"other","enabled":true,"name":"Legacy","steps":steps}),
    )
    .unwrap();
    let path = "/api/bots/bot-mail/workflows/other/run";
    assert_eq!(
        send(&s, Method::POST, path, json!({})).await.0,
        StatusCode::FORBIDDEN
    );
    steps[0].as_object_mut().unwrap().remove("args");
    for operation in ["mail.list", "mail.send"] {
        steps[0]["operation"] = json!(operation);
        db.update_bot_workflow_definition("bot-mail", "other", &json!({"steps":steps}))
            .unwrap();
        let legacy = db.get_bot_workflow_definition("bot-mail", "other").unwrap();
        assert_eq!(legacy["definition"]["steps"][0]["operation"], operation);
        assert_eq!(
            send(&s, Method::POST, path, json!({})).await.0,
            StatusCode::UNPROCESSABLE_ENTITY
        );
    }
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, false)).await.0,
        StatusCode::OK
    );
    assert_eq!(capability(&s).await, "unavailable");
    assert!(provider.calls.lock().unwrap().is_empty());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

fn move_to_remote(db: &af_desk_db::DeskDb) {
    db.upsert_exec_host(
        &json!({"hostId":"remote-workflow","kind":"ssh","label":"Remote","address":"192.0.2.1"}),
    )
    .unwrap();
    db.update_bot("bot-mail", &json!({"execHostId":"remote-workflow"}))
        .unwrap();
}

#[tokio::test]
async fn remote_execution_host_cannot_receive_local_permission() {
    let root = temp_root("workflow-host");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let id = setup(&s, "workflow", false).await;
    let db = s.state().db.clone().unwrap();
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
        StatusCode::OK
    );
    assert_eq!(capability(&s).await, "available");
    move_to_remote(&db);
    assert_eq!(capability(&s).await, "unavailable");
    let run = send(&s, Method::POST, RUN, json!({"workflowRunId":"remote"})).await;
    assert_eq!(run.0, StatusCode::SERVICE_UNAVAILABLE, "{}", run.1);
    assert_eq!(run.1["error"]["code"], "capability_unavailable");
    assert!(db.list_workflow_steps("remote").is_err());
    let denied = send(&s, Method::PUT, GRANT, permission(&id, true)).await;
    assert_eq!(denied.1["error"]["code"], "host_unavailable", "{denied:?}");
    let boot = db.start_personal_workflow_server().unwrap();
    let who = af_desk_db::personal_connections::ReadPrincipal {
        owner: db.oauth_owner(false).unwrap().account,
        bot: "bot-mail".into(),
        device: af_desk_db::bot_workflows::personal::device(
            &db.get_bot_workflow_definition("bot-mail", "mail-filter")
                .unwrap(),
        ),
        context: af_desk_db::personal_connections::ReadContext::Workflow("mail-filter".into()),
    };
    assert!(matches!(
        db.begin_personal_workflow(&boot, &id, who, Some("remote")),
        Err(af_desk_db::DbError::InvalidInput {
            code: "host_unavailable",
            ..
        })
    ));
    assert_eq!(capability(&s).await, "unavailable");
    assert!(provider.calls.lock().unwrap().is_empty());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn only_local_owner_may_grant_or_execute_and_direct_scope_never_borrows_the_run() {
    use af_desk_db::{
        bot_workflows::personal::device,
        personal_connections::{ReadContext, ReadPrincipal},
    };
    use af_desk_server::{
        auth::IngressMode,
        routes_batch3::{
            Batch3Context, bot_workflows::handle_bot_workflows_subroute, try_handle_batch3,
        },
    };
    let root = temp_root("workflow-owner");
    let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let provider = gmail::provider(&s).await;
    let id = setup(&s, "workflow", false).await;
    let state = s.state();
    let db = state.db.as_ref().unwrap();
    let mut who = ReadPrincipal {
        owner: db.oauth_owner(false).unwrap().account,
        device: "local".into(),
        bot: "bot-mail".into(),
        context: ReadContext::Direct("private".into()),
    };
    db.set_personal_read_permission(&id, &who, "mail.list", true)
        .unwrap();
    assert_eq!(capability(&s).await, "unavailable");
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
        StatusCode::OK
    );
    assert!(
        db.with_personal_read(&id, &who, "mail.list", None, |_| ())
            .is_ok()
    );
    assert_eq!(
        send(
            &s,
            Method::POST,
            "/api/personal-connections/read",
            gmail::search(&id)
        )
        .await
        .0,
        StatusCode::FORBIDDEN
    );
    who.context = ReadContext::Workflow("mail-filter".into());
    who.device = device(
        &db.get_bot_workflow_definition("bot-mail", "mail-filter")
            .unwrap(),
    );
    assert!(
        db.with_personal_read(&id, &who, "mail.list", None, |_| ())
            .is_err()
    );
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
    for (method, path, payload) in [
        (Method::PUT, GRANT, permission(&id, false)),
        (Method::POST, RUN, json!({})),
    ] {
        let mobile = support::http_req_with_bearer(
            s.port(),
            method.clone(),
            path,
            token,
            Some(payload.clone()),
        )
        .await
        .unwrap();
        assert_eq!(mobile.0, StatusCode::FORBIDDEN, "{path} {}", mobile.1);
        let data = serde_json::to_vec(&payload).unwrap();
        let ctx = Batch3Context {
            model_discovery: &state.model_discovery,
            db,
            b2: &state.batch2_state,
            state: &state.batch3_state,
            realtime: &state.batch4_state,
            data_dir: &root,
            host_state: &state.host_state,
            ingress_mode: &IngressMode::TailscaleServe {
                host: "test.invalid".into(),
            },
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
        let remote = if path == RUN {
            handle_bot_workflows_subroute(&method, "bot-mail", "workflows/mail-filter/run", &ctx)
                .await
        } else {
            try_handle_batch3(&method, path, &ctx).await
        };
        assert_eq!(remote.unwrap().status(), StatusCode::FORBIDDEN);
    }
    assert_eq!(capability(&s).await, "available");
    assert!(provider.calls.lock().unwrap().is_empty());
    assert_eq!(
        send(&s, Method::PUT, GRANT, permission(&id, false)).await.0,
        StatusCode::OK
    );
    let boot = db.start_personal_workflow_server().unwrap();
    assert!(matches!(
        db.begin_personal_workflow(&boot, &id, who, Some("direct-only")),
        Err(af_desk_db::DbError::Forbidden {
            code: "personal_read_denied",
            ..
        })
    ));
    assert!(db.list_workflow_steps("direct-only").is_err());
    drop(state);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn incomplete_mail_never_commits_counts_and_reports_the_reason_only_to_the_caller() {
    for (term, reason) in [
        ("today", "missing_items"),
        ("paged", "more_pages"),
        ("offline", ""),
    ] {
        let root = temp_root("workflow-incomplete");
        let (s, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
        let _provider = gmail::provider(&s).await;
        let id = setup(&s, term, false).await;
        assert_eq!(
            send(&s, Method::PUT, GRANT, permission(&id, true)).await.0,
            StatusCode::OK
        );
        let (code, body) = send(&s, Method::POST, RUN, json!({"workflowRunId":"incomplete"})).await;
        assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(body["error"]["code"], "source_unavailable");
        assert_eq!(body["error"]["reason"].as_str().unwrap_or_default(), reason);
        assert!(body.get("outcome").is_none());
        let db = s.state().db.clone().unwrap();
        db.with_conn(|tx|{
            let row=tx.query_row("SELECT status,completed_steps FROM workflow_runs WHERE workflow_run_id='incomplete'",[],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?;
            assert_eq!(row,("FAILED".to_string(),0));
            Ok(())
        }).unwrap();
        drop(db);
        s.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}
