#![forbid(unsafe_code)]
#[path = "../common/personal.rs"]
mod personal;
#[path = "../common/codemode.rs"]
pub mod support;
use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use hyper::{Method, StatusCode};
use personal::*;
use serde_json::{Value, json};
use std::sync::atomic::Ordering;
use std::{fs, sync::Arc};
use support::http_req_with_bearer;
use tokio::net::TcpStream;
use url::Url;
#[tokio::test]
async fn return_is_local_single_use_and_bound_to_start_session() {
    let root = temp_root("return");
    let (srv, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let flow = start(&srv, "personal-a", false).await;
    let port = Url::parse(flow["redirectUri"].as_str().unwrap())
        .unwrap()
        .port()
        .unwrap();
    assert_ne!(port, srv.port());
    let mut request = completion(&flow);
    request["code"] = json!("untrusted");
    let invalid = post(&srv, "personal-a", "complete", request).await;
    assert_eq!(invalid.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(invalid.1["error"]["code"], "invalid_oauth_input");
    assert_eq!(
        callback(&flow, "wrong", "fake").await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(&srv, "personal-a", "complete", completion(&flow))
            .await
            .0,
        StatusCode::ACCEPTED
    );
    assert_eq!(
        callback(&flow, flow["state"].as_str().unwrap(), "fake").await,
        StatusCode::OK
    );
    let mut other = completion(&flow);
    other["session"] = json!("other");
    assert!(
        post(&srv, "personal-a", "complete", other)
            .await
            .0
            .is_client_error()
    );
    assert!(
        post(&srv, "personal-b", "complete", completion(&flow))
            .await
            .0
            .is_client_error()
    );
    srv.expire_test_oauth_sessions();
    assert!(
        post(&srv, "personal-a", "complete", completion(&flow))
            .await
            .0
            .is_client_error()
    );
    assert!(TcpStream::connect(("127.0.0.1", port)).await.is_err());
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

use http_body_util::{BodyExt, Full};
use std::sync::atomic::AtomicUsize;
use tokio::sync::Notify;

#[derive(Default)]
struct Provider {
    exchanges: AtomicUsize,
    refreshes: AtomicUsize,
    revokes: AtomicUsize,
    entered: Notify,
    resume: Notify,
}

async fn provider(server: &RunningServer) -> Arc<Provider> {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    server
        .set_connector_egress_override("connector.test.example:80", listener.local_addr().unwrap());
    let results = Arc::new(Provider::default());
    let state = results.clone();
    tokio::spawn(async move {
        while let Ok((sock, _)) = listener.accept().await {
            let state = state.clone();
            tokio::spawn(async move {
                let service = hyper::service::service_fn(
                    move |req: http::Request<hyper::body::Incoming>| {
                        let state = state.clone();
                        async move {
                            let (parts, body) = req.into_parts();
                            let data = body.collect().await.unwrap().to_bytes();
                            let fields: std::collections::HashMap<_, _> =
                                url::form_urlencoded::parse(&data).collect();
                            let mut status = 200;
                            let value = match parts.uri.path() {
                                "/token" => {
                                    let refreshing = fields["grant_type"] == "refresh_token";
                                    let code = if refreshing {
                                        state.refreshes.fetch_add(1, Ordering::SeqCst);
                                        fields["refresh_token"]
                                            .strip_prefix("MOCK_REFRESH_")
                                            .unwrap()
                                    } else {
                                        assert!(fields["code_verifier"].len() >= 43);
                                        assert!(
                                            fields["redirect_uri"].starts_with("http://127.0.0.1:")
                                        );
                                        state.exchanges.fetch_add(1, Ordering::SeqCst);
                                        fields["code"].as_ref()
                                    };
                                    if refreshing && code == "late" {
                                        state.entered.notify_one();
                                        state.resume.notified().await;
                                    }
                                    if refreshing && code == "revoked" {
                                        status = 400;
                                        json!({"error":"invalid_grant"})
                                    } else if refreshing && code == "outage" {
                                        tokio::time::sleep(std::time::Duration::from_millis(120))
                                            .await;
                                        status = 503;
                                        json!({"error":"MOCK_ACCESS_OUTAGE"})
                                    } else {
                                        let mut output = json!({"token_type":"Bearer","access_token":format!("MOCK_ACCESS_{}",if refreshing && code=="mismatch"{"other"}else{code}),"scope":if code=="partial" || (refreshing && code=="reduced"){"openid"}else{"openid https://www.googleapis.com/auth/gmail.readonly"},"expires_in":if refreshing{3600}else{20}});
                                        if !refreshing && code != "absent" {
                                            output["refresh_token"] =
                                                json!(format!("MOCK_REFRESH_{code}"));
                                        }
                                        output
                                    }
                                }
                                "/v1/userinfo" => {
                                    let subject = parts.headers["authorization"]
                                        .to_str()
                                        .unwrap()
                                        .strip_prefix("Bearer MOCK_ACCESS_")
                                        .unwrap();
                                    json!({"sub":subject})
                                }
                                "/revoke" => {
                                    state.revokes.fetch_add(1, Ordering::SeqCst);
                                    if fields["token"] == "MOCK_REFRESH_fail" {
                                        status = 400;
                                    }
                                    json!({})
                                }
                                _ => panic!("unexpected provider path"),
                            };
                            Ok::<_, std::convert::Infallible>(
                                http::Response::builder()
                                    .status(status)
                                    .body(Full::new(bytes::Bytes::from(value.to_string())))
                                    .unwrap(),
                            )
                        }
                    },
                );
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(sock), service)
                    .await;
            });
        }
    });
    results
}

async fn consent(s: &RunningServer, cid: &str, target: &Value) -> Value {
    let (status, preview) = post(s, cid, "revoke-preview", target.clone()).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        preview["otherProjectClientsMayRequireReauthentication"]
            .as_bool()
            .unwrap()
    );
    json!({"connectionId":target["connectionId"],"previewId":preview["previewId"],"confirm":true})
}

#[tokio::test]
async fn refresh_and_remote_revoke_require_the_original_account_and_current_impact() {
    let root = temp_root("oauth-members");
    let (srv, vault, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let a = link(&srv, "a", "one", false).await;
    let b = link(&srv, "b", "two", false).await;
    let (left, right) = tokio::join!(
        post(&srv, "a", "refresh", a.clone()),
        post(&srv, "a", "refresh", a.clone())
    );
    assert_eq!(left.0, StatusCode::OK, "{left:?}");
    assert_eq!(right, left);
    assert_eq!(stats.refreshes.load(Ordering::SeqCst), 1);
    assert_eq!(
        post(&srv, "b", "refresh", a.clone()).await.0,
        StatusCode::NOT_FOUND
    );
    let old = consent(&srv, "a", &a).await;
    let sibling = link(&srv, "c", "one", false).await;
    assert_eq!(post(&srv, "a", "revoke", old).await.0, StatusCode::CONFLICT);
    let preview = post(&srv, "a", "revoke-preview", a.clone()).await.1;
    assert_eq!(preview["affected"].as_array().unwrap().len(), 2);
    assert!(
        !preview
            .to_string()
            .contains(b["connectionId"].as_str().unwrap())
    );
    let mut no = consent(&srv, "a", &a).await;
    no["confirm"] = json!(false);
    assert_eq!(post(&srv, "a", "revoke", no).await.0, StatusCode::CONFLICT);
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 0);
    let confirm = consent(&srv, "a", &a).await;
    let (code, result) = post(&srv, "a", "revoke", confirm.clone()).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(result["localDeleted"], true);
    assert_eq!(result["remote"], "accepted");
    assert_eq!(
        post(&srv, "a", "revoke", confirm.clone()).await.0,
        StatusCode::CONFLICT
    );
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 1);
    assert_eq!(stats.exchanges.load(Ordering::SeqCst), 3);
    let log = fs::read_to_string(root.join("shadow.jsonl")).unwrap();
    assert!(log.contains("/oauth/complete"));
    assert!(!log.contains("MOCK_"));
    assert!(!log.contains(TOKEN));
    assert!(!log.contains(confirm["previewId"].as_str().unwrap()));
    for (id, present) in [(a, false), (b, true), (sibling, true)] {
        let key = format!("personal.{}", id["connectionId"].as_str().unwrap());
        assert_eq!(vault.get_secret(&key).is_some(), present);
    }
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn remote_revoke_during_rotation_disables_locally_and_never_uses_stale_token() {
    let root = temp_root("oauth-inflight");
    let (srv, vault, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let target = link(&srv, "a", "late", false).await;
    let confirm = consent(&srv, "a", &target).await;
    let (refresh, cancel) = tokio::join!(post(&srv, "a", "refresh", target.clone()), async {
        tokio::time::timeout(std::time::Duration::from_secs(5), stats.entered.notified())
            .await
            .unwrap();
        let result = post(&srv, "a", "revoke", confirm).await;
        stats.resume.notify_one();
        result
    });
    assert_eq!(cancel.1["remote"], "unknown");
    assert_eq!(cancel.1["localDeleted"], true);
    assert_eq!(refresh.0, StatusCode::CONFLICT);
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 0);
    assert!(
        vault
            .get_secret(&format!(
                "personal.{}",
                target["connectionId"].as_str().unwrap()
            ))
            .is_none()
    );
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn permission_errors_outage_and_unknown_remote_status_are_distinct() {
    let root = temp_root("oauth-error");
    let (srv, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let (status, data) = connect(&srv, "a", "partial", false).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(data["error"]["code"], "insufficient_scope");
    for case in ["absent", "outage", "revoked"] {
        let target = link(&srv, case, case, false).await;
        let response = if case == "outage" {
            let before = stats.refreshes.load(Ordering::SeqCst);
            let (one, two) = tokio::join!(
                post(&srv, case, "refresh", target.clone()),
                post(&srv, case, "refresh", target.clone())
            );
            assert_eq!(one, two);
            assert_eq!(stats.refreshes.load(Ordering::SeqCst) - before, 1);
            one
        } else {
            post(&srv, case, "refresh", target.clone()).await
        };
        match case {
            "absent" => assert_eq!(response.1["error"]["code"], "refresh_missing"),
            "outage" => assert_eq!(response.1["error"]["code"], "source_unavailable"),
            _ => {
                assert_eq!(response.1["error"]["code"], "grant_revoked");
                assert_eq!(
                    post(&srv, case, "refresh", target).await.0,
                    StatusCode::NOT_FOUND
                );
            }
        }
        assert!(!response.1.to_string().contains("MOCK_"));
    }
    let target = link(&srv, "f", "fail", false).await;
    let confirm = consent(&srv, "f", &target).await;
    let result = post(&srv, "f", "revoke", confirm).await.1;
    assert_eq!(result["remote"], "failed");
    assert_eq!(result["localDeleted"], true);
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 1);
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn only_explicit_remember_survives_restart_and_storage_failure_never_falls_back() {
    let root = temp_root("oauth-restart");
    let keys = Arc::new(InMemoryKeyStore::new());
    let (srv, vault, dir) = spawn_test_server(&root, keys.clone()).await;
    let _provider = provider(&srv).await;
    let temporary = link(&srv, "temporary", "memory", false).await;
    let saved = link(&srv, "saved", "saved", true).await;
    let encrypted = fs::read(dir.join(af_desk_server::vault::VAULT_FILE_NAME)).unwrap();
    assert!(!String::from_utf8_lossy(&encrypted).contains("MOCK_"));
    keys.set_read_failure(Some(af_desk_server::vault::KeyStoreError::AccessFailed(
        "locked".into(),
    )));
    let (status, failed) = connect(&srv, "locked", "locked", true).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(failed["error"]["code"], "protected_storage_unavailable");
    assert_eq!(vault.list_entries().len(), 2);
    let (status, renewed) = post(&srv, "temporary", "refresh", temporary.clone()).await;
    assert_eq!(status, StatusCode::OK, "{renewed}");
    assert_eq!(
        fs::read(dir.join(af_desk_server::vault::VAULT_FILE_NAME)).unwrap(),
        encrypted
    );
    keys.set_read_failure(None);
    srv.shutdown().await;
    drop(vault);
    let (again, _, _) = spawn_test_server(&root, keys).await;
    let stats = provider(&again).await;
    assert_eq!(
        post(&again, "temporary", "refresh", temporary).await.1["error"]["code"],
        "reauth_required"
    );
    assert_eq!(
        post(&again, "saved", "refresh", saved).await.0,
        StatusCode::OK
    );
    assert_eq!(stats.refreshes.load(Ordering::SeqCst), 1);
    again.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn only_matching_cancellation_closes_the_listener_and_preview_expires() {
    let root = temp_root("oauth-cancel");
    let (srv, _, _) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let old = start(&srv, "a", false).await;
    assert_eq!(
        send_return(&old, "state=invalid&error=access_denied").await,
        StatusCode::BAD_REQUEST
    );
    let state = old["state"].as_str().unwrap();
    assert_eq!(
        send_return(&old, &format!("state={state}&state={state}&code=one")).await,
        StatusCode::BAD_REQUEST
    );
    assert_eq!(
        post(
            &srv,
            "a",
            "start",
            json!({"kind":"gmail","personal":true,"clientId":"test-client"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    assert_eq!(
        send_return(&old, &format!("state={state}&error=access_denied")).await,
        StatusCode::OK
    );
    let second = start(&srv, "a", false).await;
    assert_eq!(
        post(
            &srv,
            "a",
            "cancel",
            json!({"personal":true,"state":second["state"],"session":"wrong-session"})
        )
        .await
        .0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        post(&srv, "a", "cancel", completion(&second)).await.0,
        StatusCode::OK
    );
    let target = link(&srv, "a", "after", false).await;
    let stale = post(&srv, "a", "complete", completion(&old)).await;
    assert_eq!(stale.0, StatusCode::CONFLICT);
    assert_eq!(stale.1["error"]["code"], "permission_changed");
    assert_eq!(stats.exchanges.load(Ordering::SeqCst), 1);
    let confirm = consent(&srv, "a", &target).await;
    srv.expire_test_oauth_sessions();
    assert_eq!(
        post(&srv, "a", "revoke", confirm).await.0,
        StatusCode::CONFLICT
    );
    let path = format!(
        "/api/personal-connections/revoke/{}",
        target["connectionId"].as_str().unwrap()
    );
    assert_eq!(
        http_req_with_bearer(srv.port(), Method::DELETE, &path, TOKEN, None)
            .await
            .unwrap()
            .0,
        StatusCode::OK
    );
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 0);
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn legacy_connectors_stay_separate_and_stop_epoch_invalidates_a_pending_return() {
    let root = temp_root("oauth-isolation");
    let (srv, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let db = af_desk_db::DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    db.upsert_connector_with_vault_meta(
        &json!({"id":"existing","kind":"gmail","state":"connected"}),
        None,
        None,
        None,
    )
    .unwrap();
    let old = post(
        &srv,
        "existing",
        "start",
        json!({"kind":"gmail","personal":true,"clientId":"test-client"}),
    )
    .await;
    assert_eq!(old.0, StatusCode::CONFLICT);
    let flow = start(&srv, "new", false).await;
    assert_eq!(
        callback(&flow, flow["state"].as_str().unwrap(), "before-stop").await,
        StatusCode::OK
    );
    db.set_estop_with_expired_approvals(true).unwrap();
    db.set_estop_with_expired_approvals(false).unwrap();
    let stopped = post(&srv, "new", "complete", completion(&flow)).await;
    assert_eq!(stopped.0, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(stopped.1["error"]["code"], "invalid_oauth_input");
    assert_eq!(stats.exchanges.load(Ordering::SeqCst), 0);
    drop(db);
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn personal_source_is_not_a_legacy_poll_target_and_partial_refresh_keeps_revocation() {
    let root = temp_root("oauth-partial");
    let (srv, _, dir) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let stats = provider(&srv).await;
    let db = af_desk_db::DeskDb::open(&dir.join("agentflow.db"), None).unwrap();
    let target = link(&srv, "private", "reduced", false).await;
    assert!(
        db.get_connector_runtime_record("private")
            .unwrap()
            .is_none()
    );
    assert!(db.list_connectors_rich().unwrap().is_empty());
    assert!(!db.delete_connector("private").unwrap());
    assert!(
        db.upsert_connector_with_vault_meta(
            &json!({"id":"private","kind":"gmail","state":"connected"}),
            None,
            None,
            None
        )
        .is_err()
    );
    let who = db.oauth_owner(false).unwrap();
    assert!(
        db.link_personal_google(&who, "private", "different", None, |_| panic!())
            .is_err()
    );
    let id = target["connectionId"].as_str().unwrap();
    db.create_bot(&json!({"botId":"bot-conn-pa","slug":"bot-conn-pa","displayName":"Connector Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let principal = af_desk_db::personal_connections::ReadPrincipal {
        owner: who.account,
        device: "local".into(),
        bot: "bot-conn-pa".into(),
        context: af_desk_db::personal_connections::ReadContext::Direct("private".into()),
    };
    db.set_personal_read_permission(id, &principal, "mail.list", true)
        .unwrap();
    let permit = db
        .with_personal_read(id, &principal, "mail.list", None, |p| p)
        .unwrap();
    assert_eq!(permit.account, "reduced");
    assert_eq!(permit.kind, "gmail");
    let old = consent(&srv, "private", &target).await;
    let response = post(&srv, "private", "refresh", target.clone()).await;
    assert_eq!(response.1["error"]["code"], "insufficient_scope");
    assert_eq!(
        post(&srv, "private", "revoke", old).await.0,
        StatusCode::CONFLICT
    );
    assert!(
        db.with_personal_read(id, &principal, "mail.list", None, |_| ())
            .is_err()
    );
    assert!(
        db.set_personal_read_permission(id, &principal, "mail.list", true)
            .is_err()
    );
    let confirm = consent(&srv, "private", &target).await;
    assert_eq!(
        post(&srv, "private", "revoke", confirm).await.1["remote"],
        "accepted"
    );
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 1);
    let swapped = link(&srv, "swap", "mismatch", false).await;
    assert_eq!(
        post(&srv, "swap", "refresh", swapped.clone()).await.1["error"]["code"],
        "account_mismatch"
    );
    assert_eq!(
        post(&srv, "swap", "revoke-preview", swapped).await.0,
        StatusCode::NOT_FOUND
    );
    assert_eq!(stats.revokes.load(Ordering::SeqCst), 1);
    drop(db);
    srv.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
