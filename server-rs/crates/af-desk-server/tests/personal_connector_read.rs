#![forbid(unsafe_code)]

#[path = "common/codemode.rs"]
pub mod support;

use http::{Method, StatusCode};
use serde_json::json;
use support::{TEST_TOKEN, http_req_with_bearer, spawn_server_subprocess, unique_temp_dir};

#[tokio::test]
async fn personal_read_requires_its_own_capability_and_canonical_route() {
    let root = unique_temp_dir("pa02");
    let server = spawn_server_subprocess(&root, None, &[]).await;
    let send =
        |path| http_req_with_bearer(server.port, Method::POST, path, TEST_TOKEN, Some(json!({})));
    let (code, body) = send("/api/personal-connections/read").await.unwrap();
    assert_eq!(code, StatusCode::SERVICE_UNAVAILABLE, "{body}");
    assert_eq!(
        body["error"]["capability"],
        "personal_assist.connector_read"
    );
    for path in [
        "/api/personal-connections/read/",
        "/api/personal-connections/re%61d",
        "/api/personal-connections/read/missing",
    ] {
        assert_eq!(send(path).await.unwrap().0, StatusCode::NOT_FOUND, "{path}");
    }
    let db = DeskDb::open(&server.data_dir.join("agentflow.db"), None).unwrap();
    let (id, who) = setup(&db);
    let path = format!("/api/personal-connections/revoke/{id}");
    let (status, error) = http_req_with_bearer(
        server.port,
        Method::DELETE,
        "/api/personal-connections/revoke/missing",
        TEST_TOKEN,
        None,
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(error["error"]["code"], "personal_connection_not_found");
    let (status, error) = http_req_with_bearer(
        server.port,
        Method::DELETE,
        &path,
        TEST_TOKEN,
        Some(json!({"owner":"SYNTHETIC_RAW_MARKER"})),
    )
    .await
    .unwrap();
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert!(!error.to_string().contains("SYNTHETIC_RAW_MARKER"));
    db.with_personal_read(&id, &who, "mail.list", None, |_| ())
        .unwrap();
    for _ in 0..2 {
        let (status, result) =
            http_req_with_bearer(server.port, Method::DELETE, &path, TEST_TOKEN, None)
                .await
                .unwrap();
        assert_eq!(status, StatusCode::OK, "{result}");
        assert_eq!(result, json!({"revoked":true}));
    }
    assert!(
        db.with_personal_read(&id, &who, "mail.list", None, |_| ())
            .is_err()
    );
    drop(db);
    drop(server);
    std::fs::remove_dir_all(root).unwrap();
}

use af_desk_db::{
    DeskDb,
    personal_connections::{ReadContext, ReadPrincipal},
};
use af_desk_server::personal_connections::{Query, ReadError, ReadService};
use bytes::Bytes;
use serde_json::Value;
use std::cell::Cell;

fn setup(db: &DeskDb) -> (String, ReadPrincipal) {
    let owner = db.personal_install_owner(true).unwrap().unwrap().0;
    db.create_bot(&json!({"botId":"bot-conn-pa","slug":"bot-conn-pa","displayName":"Connector Bot","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    db.upsert_connector_with_vault_meta(
        &json!({"id":"gmail-a","kind":"gmail","state":"connected"}),
        None,
        None,
        None,
    )
    .unwrap();
    let id = db
        .link_verified_personal_account(&owner, "gmail-a", "provider-1")
        .unwrap();
    let who = ReadPrincipal {
        owner,
        device: "local".into(),
        bot: "bot-conn-pa".into(),
        context: ReadContext::Direct("private".into()),
    };
    db.set_personal_read_permission(&id, &who, "mail.list", true)
        .unwrap();
    (id, who)
}

fn fixture() -> (DeskDb, String, ReadPrincipal) {
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let (id, who) = setup(&db);
    (db, id, who)
}

fn request(id: &str) -> Value {
    json!({"connectorId":id,"operation":"mail.list","args":{"limit":2},"requestId":"r1"})
}

fn reply(
    result: Result<Bytes, ReadError>,
) -> tokio::sync::oneshot::Receiver<Result<Bytes, ReadError>> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    tx.send(result).unwrap();
    rx
}

const EMPTY: Bytes = Bytes::from_static(br#"{"items":[],"missing":0}"#);

#[tokio::test]
async fn only_bound_scope_dispatches_and_only_typed_arguments_pass() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    let calls = Cell::new(0);
    let dispatch = |q: Query| {
        calls.set(calls.get() + 1);
        assert_eq!(q.permit.account, "provider-1");
        reply(Ok(EMPTY))
    };
    let read = |p: &ReadPrincipal, req: Value, on| {
        let p = p.clone();
        let bytes = serde_json::to_vec(&req).unwrap();
        let server = &service;
        let db = &db;
        async move {
            server
                .execute(db, &p, move || on, &bytes, dispatch, |page| page.status)
                .await
        }
    };
    let workflow = ReadPrincipal {
        context: ReadContext::Workflow("private".into()),
        ..who.clone()
    };
    for principal in [
        workflow.clone(),
        ReadPrincipal {
            context: ReadContext::Direct("elsewhere".into()),
            ..who.clone()
        },
        ReadPrincipal {
            owner: "other".into(),
            ..who.clone()
        },
        ReadPrincipal {
            bot: "bot-b".into(),
            ..who.clone()
        },
        ReadPrincipal {
            device: "phone".into(),
            ..who.clone()
        },
    ] {
        assert!(read(&principal, request(&id), true).await.is_err());
    }
    assert!(read(&who, request("gmail-a"), true).await.is_err());
    assert_eq!(
        read(&who, request(&id), false).await,
        Err(ReadError::Disabled)
    );
    for (key, value) in [
        ("owner", json!("owner")),
        ("operation", json!("mail.send")),
        (
            "args",
            json!({"limit":1,"url":"https://invalid","token":"SYNTHETIC_RAW_MARKER"}),
        ),
        ("args", json!({"limit":21})),
        ("args", json!({"limit":0})),
    ] {
        let mut req = request(&id);
        req[key] = value;
        assert_eq!(read(&who, req, true).await, Err(ReadError::Invalid));
    }
    assert_eq!(calls.get(), 0);
    assert_eq!(read(&who, request(&id), true).await, Ok("ok"));
    assert_eq!(calls.get(), 1);
    db.set_personal_read_permission(&id, &workflow, "mail.list", true)
        .unwrap();
    assert_eq!(read(&workflow, request(&id), true).await, Ok("ok"));
    assert_eq!(calls.get(), 2);
}

#[tokio::test]
async fn stale_or_revoked_responses_are_never_published() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    for change in 0..3 {
        let (send, receive) = tokio::sync::oneshot::channel();
        let (started, wait) = tokio::sync::oneshot::channel();
        let body = serde_json::to_vec(&request(&id)).unwrap();
        let read = service.execute(
            &db,
            &who,
            || true,
            &body,
            |_| {
                started.send(()).unwrap();
                receive
            },
            |_| panic!("late publication"),
        );
        let update = async {
            wait.await.unwrap();
            match change {
                0 => {
                    db.set_personal_read_permission(&id, &who, "mail.list", false)
                        .unwrap();
                    db.set_personal_read_permission(&id, &who, "mail.list", true)
                        .unwrap();
                }
                1 => {
                    db.set_estop_with_expired_approvals(true).unwrap();
                    db.set_estop_with_expired_approvals(false).unwrap();
                }
                _ => {
                    assert!(db.revoke_personal_connection(&who.owner, &id).unwrap());
                }
            }
            send.send(Ok(EMPTY)).unwrap();
        };
        let (result, ()) = tokio::join!(read, update);
        assert_eq!(result, Err(ReadError::Changed));
    }
    assert!(db.revoke_personal_connection(&who.owner, &id).unwrap());
    assert!(db.revoke_personal_connection("other", &id).is_err());
    let fresh = db
        .link_verified_personal_account(&who.owner, "gmail-a", "provider-1")
        .unwrap();
    db.set_personal_read_permission(&fresh, &who, "mail.list", true)
        .unwrap();
    db.finish_personal_cleanup(&who.owner, &id).unwrap();
    assert!(!db.revoke_personal_connection(&who.owner, &id).unwrap());
    db.with_personal_read(&fresh, &who, "mail.list", None, |_| ())
        .unwrap();
    db.delete_connector_atomic("gmail-a", None).unwrap();
    assert!(
        db.with_personal_read(&fresh, &who, "mail.list", None, |_| ())
            .is_err()
    );
    assert!(db.revoke_personal_connection(&who.owner, &fresh).unwrap());
}

#[tokio::test]
async fn scoped_pagination_and_safe_provider_errors() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    let body = serde_json::to_vec(&request(&id)).unwrap();
    let execute = |result| {
        service.execute(
            &db,
            &who,
            || true,
            &body,
            move |_| reply(result),
            |page| serde_json::to_value(page).unwrap(),
        )
    };
    for e in [ReadError::Reauthenticate, ReadError::Unavailable] {
        assert_eq!(execute(Err(e)).await, Err(e));
    }
    for raw in [
        Bytes::from_static(br#"{"items":[],"missing":0,"token":"SYNTHETIC_RAW_MARKER"}"#),
        Bytes::from(vec![0; 65537]),
    ] {
        assert_eq!(execute(Ok(raw)).await, Err(ReadError::Unavailable));
    }
    let page = execute(Ok(Bytes::from_static(
        br#"{"items":[],"missing":1,"next":"SYNTHETIC_RAW_MARKER"}"#,
    )))
    .await
    .unwrap();
    assert_eq!(page["status"], "partial");
    assert!(!page.to_string().contains("SYNTHETIC_RAW_MARKER"));
    let mut next = request(&id);
    next["args"]["cursor"] = page["nextCursor"].clone();
    db.set_personal_read_permission(&id, &who, "mail.list", true)
        .unwrap();
    assert_eq!(
        service
            .execute(
                &db,
                &who,
                || true,
                &serde_json::to_vec(&next).unwrap(),
                |_| reply(Err(ReadError::Denied)),
                |_| ()
            )
            .await,
        Err(ReadError::Changed)
    );
}

#[tokio::test]
async fn disconnect_does_not_revive_a_permission_and_new_accounts_start_locked() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    let other = db
        .link_verified_personal_account(&who.owner, "gmail-a", "provider-2")
        .unwrap();
    assert!(
        db.with_personal_read(&other, &who, "mail.list", None, |_| ())
            .is_err()
    );
    assert!(
        db.set_personal_read_permission(&other, &who, "mail.send", true)
            .is_err()
    );
    let result = service
        .execute(
            &db,
            &who,
            || true,
            &serde_json::to_vec(&request(&other)).unwrap(),
            |_| panic!("other account dispatched"),
            |_| (),
        )
        .await;
    assert_eq!(result, Err(ReadError::Denied));
    for state in ["disconnected", "connected"] {
        db.upsert_connector_with_vault_meta(
            &json!({"id":"gmail-a","kind":"gmail","state":state}),
            None,
            None,
            None,
        )
        .unwrap();
    }
    assert!(
        db.with_personal_read(&id, &who, "mail.list", None, |_| ())
            .is_err()
    );
    assert!(db.revoke_personal_connection(&who.owner, &id).unwrap());
}

#[tokio::test]
async fn closing_the_gate_prevents_dispatch_or_publication() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    for phase in [2, 3] {
        let gate = Cell::new(0);
        let calls = Cell::new(0);
        let result = service
            .execute(
                &db,
                &who,
                || {
                    gate.set(gate.get() + 1);
                    gate.get() < phase
                },
                &serde_json::to_vec(&request(&id)).unwrap(),
                |_| {
                    calls.set(calls.get() + 1);
                    reply(Ok(EMPTY))
                },
                |_| panic!("disabled publication"),
            )
            .await;
        assert_eq!(result, Err(ReadError::Disabled));
        assert_eq!(calls.get(), phase - 2);
    }
}

#[tokio::test]
async fn opaque_references_are_scoped_and_the_cursor_is_single_use() {
    let (db, id, who) = fixture();
    let service = ReadService::default();
    let mut req = request(&id);
    let page=service.execute(&db,&who,||true,&serde_json::to_vec(&req).unwrap(),|_|reply(Ok(Bytes::from_static(br#"{"items":[{"subject":"Untrusted text","sender":"external","receivedAt":"2026-12-01T00:00:00Z"}],"next":"internal-position","missing":0}"#))),|page|page).await.unwrap();
    assert_eq!(page.items.len(), 1);
    let source = page.source;
    req["args"]["cursor"] = json!(page.next_cursor.unwrap());
    let send = |q: Query| {
        assert_eq!(q.cursor.as_deref(), Some("internal-position"));
        assert!(service.source_matches(&source, &who, &q, "mail.list"));
        assert!(!service.source_matches(&source, &who, &q, "mail.read"));
        assert!(!service.source_matches(
            &source,
            &ReadPrincipal {
                device: "changed".into(),
                ..who.clone()
            },
            &q,
            "mail.list"
        ));
        reply(Ok(EMPTY))
    };
    let body = serde_json::to_vec(&req).unwrap();
    assert_eq!(
        service
            .execute(&db, &who, || true, &body, send, |page| page.status)
            .await,
        Ok("ok")
    );
    assert_eq!(
        service
            .execute(&db, &who, || true, &body, |_| panic!("replay"), |_| ())
            .await,
        Err(ReadError::Changed)
    );
}

#[test]
fn no_duplicate_active_binding_but_relink_during_cleanup_is_safe() {
    let (db, first, who) = fixture();
    assert!(
        db.link_verified_personal_account(&who.owner, "gmail-a", "provider-1")
            .is_err()
    );
    assert!(db.revoke_personal_connection(&who.owner, &first).unwrap());
    let second = db
        .link_verified_personal_account(&who.owner, "gmail-a", "provider-1")
        .unwrap();
    assert_ne!(first, second);
    db.finish_personal_cleanup(&who.owner, &first).unwrap();
    db.set_personal_read_permission(&second, &who, "mail.list", true)
        .unwrap();
}

#[tokio::test]
async fn local_revoke_retries_after_vault_recovery_and_preserves_other_credentials() {
    use af_desk_server::vault::{
        AFDESK_VAULT_KEY_ENV, MapEnvLookup, PersistenceMode, ServerVault, UnavailableKeyStore,
    };
    use std::sync::Arc;
    let root = unique_temp_dir("local-revoke");
    let data = root.join("data");
    let db = DeskDb::open(&data.join("agentflow.db"), Some(&support::migrations_dir())).unwrap();
    let (id, who) = setup(&db);
    let path = format!("/api/personal-connections/revoke/{id}");
    let key = format!("personal.{id}");
    let master = "17".repeat(32);
    let open = || {
        ServerVault::with_backends(
            Some(data.clone()),
            Arc::new(UnavailableKeyStore),
            Arc::new(MapEnvLookup::from_pairs([(
                AFDESK_VAULT_KEY_ENV,
                master.as_str(),
            )])),
        )
    };
    let vault = open();
    for name in [&key[..], "personal.sibling", "connector.gmail-a"] {
        vault
            .set_secret(name, "SYNTHETIC_RAW_MARKER", PersistenceMode::Remember)
            .unwrap();
    }
    drop(vault);
    for (secret, expected) in [
        ("invalid", StatusCode::SERVICE_UNAVAILABLE),
        (master.as_str(), StatusCode::OK),
    ] {
        let server = spawn_server_subprocess(
            &root,
            None,
            &[
                ("AFDESK_TEST", Some("1")),
                (AFDESK_VAULT_KEY_ENV, Some(secret)),
            ],
        )
        .await;
        let (status, body) =
            http_req_with_bearer(server.port, Method::DELETE, &path, TEST_TOKEN, None)
                .await
                .unwrap();
        assert_eq!(status, expected, "{body}");
        assert!(!body.to_string().contains("SYNTHETIC_RAW_MARKER"));
        assert!(
            db.with_personal_read(&id, &who, "mail.list", None, |_| ())
                .is_err()
        );
        drop(server);
    }
    let restored = open();
    restored.load_persisted().unwrap();
    assert!(restored.get_secret(&key).is_none());
    assert!(restored.get_secret("personal.sibling").is_some());
    assert!(restored.get_secret("connector.gmail-a").is_some());
    drop(db);
    std::fs::remove_dir_all(root).unwrap();
}
