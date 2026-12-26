#![forbid(unsafe_code)]

#[path = "../common/personal.rs"]
pub mod personal;
#[path = "../common/codemode.rs"]
pub mod support;

use af_desk_server::{server::RunningServer, vault::InMemoryKeyStore};
use hyper::{Method, StatusCode};
use personal::*;
use serde_json::{Value, json};
use std::{fs, sync::Arc};

const GRANT: &str = "/api/personal-connections/chat-permission";
const CHAT: &str = "/api/bots/bot-cal/messages";
const OP: &str = "calendar.availability";
const SCOPE: &str = "https://www.googleapis.com/auth/calendar.freebusy";

async fn send(s: &RunningServer, path: &str, body: Value) -> (StatusCode, Value) {
    support::http_req_with_bearer(
        s.port(),
        if path == GRANT {
            Method::PUT
        } else {
            Method::POST
        },
        path,
        TOKEN,
        Some(body),
    )
    .await
    .unwrap()
}

fn grant(id: &str, op: &str, allow: bool) -> Value {
    json!({"botId":"bot-cal","connectorId":id,"conversationId":"conv-bot-cal","operation":op,"allow":allow})
}

fn question(id: &str) -> Value {
    json!({"content":"Find one free hour","conversationId":"conv-bot-cal","personalRead":{
    "connectorId":id,"operation":OP,"requestId":"af-calendar","args":{
        "calendars":["primary"],"timeZone":"Asia/Seoul","start":"2026-12-20T13:00:00+09:00","end":"2026-12-20T18:00:00+09:00","minMinutes":60
    }}})
}

async fn consent(s: &RunningServer, cid: &str) -> Value {
    let (status, flow) = post(
        s,
        cid,
        "start",
        json!({"personal":true,"kind":"google_calendar","clientId":"test-client"}),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{}", flow["error"]);
    let url = url::Url::parse(flow["authorizeUrl"].as_str().unwrap()).unwrap();
    assert_eq!(flow["scopes"], json!(["openid", SCOPE]));
    let params: std::collections::HashMap<_, _> = url.query_pairs().collect();
    assert_eq!(params["scope"], format!("openid {SCOPE}"));
    assert_eq!(params["include_granted_scopes"], "false");
    flow
}

#[tokio::test]
async fn calendar_requires_separate_consent_and_its_own_permission() {
    let root = temp_root("calendar-access");
    let (s, p, id) = setup(&root).await;
    let other = connect_calendar(&s, "ungranted", "cal").await.1;
    let ungranted = other["connectionId"].as_str().unwrap();
    let (status, not_allowed) = send(&s, CHAT, question(ungranted)).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(not_allowed["error"]["code"], "personal_read_denied");
    let (status, not_found) = send(&s, CHAT, question("unlinked")).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(not_found["error"]["code"], "personal_connection_not_found");
    let (status, invalid) = send(&s, GRANT, grant("unlinked", OP, true)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    assert_eq!(invalid["error"]["code"], "personal_connection_not_found");
    assert_eq!(
        send(&s, GRANT, grant(&id, OP, false)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&s, CHAT, question("unlinked")).await.0,
        StatusCode::SERVICE_UNAVAILABLE
    );
    let (status, disabled) = send(&s, CHAT, question(&id)).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(disabled["error"]["code"], "capability_unavailable");
    assert_eq!(disabled["error"]["reason"], "disabled");
    assert!(p.calls.lock().unwrap().is_empty());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[derive(Default)]
struct Provider {
    calls: std::sync::Mutex<Vec<(String, Value)>>,
    calendar: std::sync::Mutex<Value>,
    revocations: std::sync::Mutex<Vec<bool>>,
    mail_calls: std::sync::Mutex<Vec<u16>>,
    entered: tokio::sync::Notify,
    resume: tokio::sync::Notify,
}

async fn provider(s: &RunningServer) -> Arc<Provider> {
    use http_body_util::{BodyExt, Full};
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    s.set_connector_egress_override("connector.test.example:80", listener.local_addr().unwrap());
    let p = Arc::new(Provider::default());
    let state = p.clone();
    tokio::spawn(async move {
        while let Ok((socket, _)) = listener.accept().await {
            let service = state.clone();
            tokio::spawn(async move {
                let handler = hyper::service::service_fn(
                    move |req: http::Request<hyper::body::Incoming>| {
                        let fixture = service.clone();
                        async move {
                            let (parts, body) = req.into_parts();
                            let raw = body.collect().await.unwrap().to_bytes();
                            let mut status = 200;
                            let data = match (parts.method.as_str(), parts.uri.path()) {
                                ("POST", "/token") => {
                                    let fields: std::collections::HashMap<_, _> =
                                        url::form_urlencoded::parse(&raw).collect();
                                    let code =
                                        fields.get("code").map(|v| v.as_ref()).unwrap_or("renew");
                                    let mut scopes = format!("openid {SCOPE}");
                                    match code {
                                        "mail" | "other" => scopes =
                                            "openid https://www.googleapis.com/auth/gmail.readonly"
                                                .into(),
                                        "broad" | "renew" => scopes
                                            .push_str(" https://www.googleapis.com/auth/calendar"),
                                        "narrow" => scopes = "openid".into(),
                                        _ => {}
                                    }
                                    json!({"token_type":"Bearer","scope":scopes,"access_token":format!("MOCK_{code}"),"refresh_token":format!("MOCK_REFRESH_{code}"),"expires_in":if code=="short"{10}else{3600}})
                                }
                                ("GET", "/v1/userinfo") => {
                                    match parts.headers.get("Authorization").map(|h| h.as_bytes()) {
                                        Some(b"Bearer MOCK_other") => {
                                            json!({"sub":"other-account"})
                                        }
                                        _ => json!({"sub":"same-account"}),
                                    }
                                }
                                ("POST", "/revoke") => {
                                    let target = url::form_urlencoded::parse(&raw)
                                        .eq([("token".into(), "MOCK_REFRESH_cal".into())])
                                        && parts.uri.query().is_none();
                                    let mut revocations = fixture.revocations.lock().unwrap();
                                    revocations.push(target);
                                    if !target || revocations.len() != 1 {
                                        status = 400;
                                    }
                                    json!({})
                                }
                                ("GET", "/gmail/v1/users/me/messages") => {
                                    status = match parts
                                        .headers
                                        .get("Authorization")
                                        .map(|h| h.as_bytes())
                                    {
                                        Some(b"Bearer MOCK_mail")
                                            if *fixture.revocations.lock().unwrap() == [true] =>
                                        {
                                            401
                                        }
                                        Some(b"Bearer MOCK_other") => 200,
                                        _ => 403,
                                    };
                                    fixture.mail_calls.lock().unwrap().push(status);
                                    json!({"messages":[]})
                                }
                                (verb, path) => {
                                    let payload: Value =
                                        serde_json::from_slice(&raw).unwrap_or_default();
                                    fixture
                                        .calls
                                        .lock()
                                        .unwrap()
                                        .push((format!("{verb} {path}"), payload.clone()));
                                    if verb != "POST"
                                        || path != "/calendar/v3/freeBusy"
                                        || parts.uri.query().is_some()
                                        || parts
                                            .headers
                                            .get("Authorization")
                                            .is_none_or(|h| h != "Bearer MOCK_cal")
                                    {
                                        status = 403;
                                        json!({})
                                    } else {
                                        let answer = fixture.calendar.lock().unwrap().clone();
                                        if answer == "pause" {
                                            fixture.entered.notify_one();
                                            fixture.resume.notified().await;
                                        }
                                        if answer == "quota" {
                                            status = 403;
                                            json!({"error":{"errors":[{"reason":"quotaExceeded"}]}})
                                        } else if let Some(code) = answer.as_u64() {
                                            status = code as u16;
                                            json!({"error":"PRIVATE_ERROR"})
                                        } else {
                                            json!({"kind":"calendar#freeBusy","timeMin":payload["timeMin"],"timeMax":payload["timeMax"],"calendars":if answer=="pause"{json!({"primary":{"busy":[]}})}else{answer}})
                                        }
                                    }
                                }
                            };
                            Ok::<_, std::convert::Infallible>(
                                http::Response::builder()
                                    .status(status)
                                    .body(Full::new(bytes::Bytes::from(data.to_string())))
                                    .unwrap(),
                            )
                        }
                    },
                );
                let _ = hyper::server::conn::http1::Builder::new()
                    .serve_connection(hyper_util::rt::TokioIo::new(socket), handler)
                    .await;
            });
        }
    });
    p
}

async fn connect_calendar(s: &RunningServer, cid: &str, code: &str) -> (StatusCode, Value) {
    let flow = consent(s, cid).await;
    assert_eq!(
        callback(&flow, flow["state"].as_str().unwrap(), code).await,
        StatusCode::OK
    );
    post(s, cid, "complete", completion(&flow)).await
}

async fn setup(root: &std::path::Path) -> (RunningServer, Arc<Provider>, String) {
    let (s, _, _) = spawn_test_server(root, Arc::new(InMemoryKeyStore::new())).await;
    let p = provider(&s).await;
    s.state().db.clone().unwrap().create_bot(&json!({"botId":"bot-cal","slug":"bot-cal","displayName":"Calendar","agentHarness":"codex","subagentConfig":{"mode":"off"}})).unwrap();
    let (code, account) = connect_calendar(&s, "calendar", "cal").await;
    assert_eq!(code, StatusCode::OK, "{}", account["error"]);
    let id = account["connectionId"].as_str().unwrap().to_owned();
    let (status, body) = send(&s, GRANT, grant(&id, OP, true)).await;
    assert_eq!(status, StatusCode::OK, "{body}");
    (s, p, id)
}

#[tokio::test]
async fn overlapping_intervals_yield_only_free_times_and_no_writes() {
    let root = temp_root("calendar-read");
    let (s, p, id) = setup(&root).await;
    *p.calendar.lock().unwrap() = json!({"primary":{"busy":[
        {"start":"2026-12-20T05:30:00Z","end":"2026-12-20T07:00:00Z"},
        {"start":"2026-12-20T05:00:00Z","end":"2026-12-20T06:00:00Z"}
    ],"summary":"PRIVATE_TITLE","attendees":["PRIVATE_NAME"]}});
    let (code, page) = send(&s, CHAT, question(&id)).await;
    assert_eq!(code, StatusCode::OK, "{}", page["error"]);
    let result = &page["result"];
    assert_eq!(result["status"], "ok");
    assert_eq!(
        result["items"],
        json!([
        {"start":"2026-12-20T13:00:00+09:00","end":"2026-12-20T14:00:00+09:00"},
        {"start":"2026-12-20T16:00:00+09:00","end":"2026-12-20T18:00:00+09:00"}])
    );
    assert!(result["source"].is_string() && result["observedAt"].is_string());
    assert!(!page.to_string().contains("PRIVATE_"));
    assert!(
        s.state()
            .db
            .clone()
            .unwrap()
            .list_bot_chat_messages("bot-cal", Some("conv-bot-cal"))
            .unwrap()
            .is_empty()
    );
    for op in ["calendar.create", "calendar.invite", "mail.send"] {
        let mut q = question(&id);
        q["personalRead"]["operation"] = json!(op);
        assert_eq!(send(&s, CHAT, q).await.0, StatusCode::UNPROCESSABLE_ENTITY);
    }
    {
        let calls = p.calls.lock().unwrap();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "POST /calendar/v3/freeBusy");
        assert_eq!(
            calls[0].1,
            json!({"timeMin":"2026-12-20T13:00:00+09:00","timeMax":"2026-12-20T18:00:00+09:00","timeZone":"UTC","items":[{"id":"primary"}],"calendarExpansionMax":1})
        );
    }
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn calendar_and_gmail_cannot_use_each_others_grants_or_expand_scopes() {
    let root = temp_root("calendar-scope");
    let (s, p, id) = setup(&root).await;
    for code in ["narrow", "broad", "mail"] {
        let (status, failed) = connect_calendar(&s, "invalid", code).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_eq!(failed["error"]["code"], "insufficient_scope");
        assert!(failed.get("connectionId").is_none());
    }
    assert_eq!(
        post(
            &s,
            "calendar",
            "start",
            json!({"personal":true,"kind":"gmail","clientId":"mail-test"})
        )
        .await
        .0,
        StatusCode::CONFLICT
    );
    let mail = link(&s, "mail", "mail", false).await;
    let gmail = mail["connectionId"].as_str().unwrap();
    let (status, preview) =
        post(&s, "calendar", "revoke-preview", json!({"connectionId":id})).await;
    assert_eq!(status, StatusCode::OK);
    let affected = preview["affected"].as_array().unwrap();
    assert_eq!(affected.len(), 2);
    assert!(affected.iter().any(|item| item["connectionId"] == gmail));
    assert!(affected.iter().any(|item| item["connectionId"] == id));
    assert_eq!(
        preview["otherProjectClientsMayRequireReauthentication"],
        true
    );
    assert_eq!(
        send(&s, GRANT, grant(gmail, OP, true)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&s, GRANT, grant(&id, "mail.list", true)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&s, GRANT, grant(gmail, "mail.list", true)).await.0,
        StatusCode::OK
    );
    assert_eq!(
        send(&s, CHAT, question(gmail)).await.0,
        StatusCode::FORBIDDEN
    );
    assert_eq!(
        send(&s, GRANT, grant(gmail, "mail.list", false)).await.0,
        StatusCode::OK
    );
    let (status, short) = connect_calendar(&s, "short", "short").await;
    assert_eq!(status, StatusCode::OK);
    let short_id = short["connectionId"].as_str().unwrap();
    assert_eq!(
        send(&s, GRANT, grant(short_id, OP, true)).await.0,
        StatusCode::OK
    );
    let (status, changed) = post(&s, "short", "refresh", json!({"connectionId":short_id})).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(changed["error"]["code"], "insufficient_scope");
    assert_eq!(
        send(&s, CHAT, question(short_id)).await.0,
        StatusCode::FORBIDDEN
    );
    assert!(p.calls.lock().unwrap().is_empty());
    *p.calendar.lock().unwrap() = json!({"primary":{"busy":[]}});
    assert_eq!(send(&s, CHAT, question(&id)).await.0, StatusCode::OK);
    assert_eq!(p.calls.lock().unwrap().len(), 1);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn missing_invalid_and_offline_are_distinct_from_a_fully_booked_day() {
    let root = temp_root("calendar-missing");
    let (s, p, id) = setup(&root).await;
    for data in [
        json!({}),
        json!({"primary":{"busy":[],"errors":[{"reason":"notFound"}]}}),
        json!({"primary":{}}),
        json!({"primary":{"busy":[{"start":"2026-12-20T07:00:00Z","end":"2026-12-20T06:00:00Z"}]}}),
    ] {
        *p.calendar.lock().unwrap() = data;
        let (status, answer) = send(&s, CHAT, question(&id)).await;
        assert_eq!(status, StatusCode::OK);
        let result = &answer["result"];
        assert_eq!(result["status"], "partial");
        assert_eq!(result["missingCalendars"], json!(["primary"]));
        assert_eq!(result["items"], json!([]));
    }
    *p.calendar.lock().unwrap() =
        json!({"primary":{"busy":[{"start":"2026-12-19T15:00:00Z","end":"2026-12-20T15:00:00Z"}]}});
    let (_, day) = send(&s, CHAT, question(&id)).await;
    assert_eq!(day["result"]["status"], "ok");
    assert_eq!(day["result"]["items"], json!([]));
    for (data, code) in [
        (json!(401), "reauth_required"),
        (json!(403), "personal_read_denied"),
        (json!("quota"), "source_unavailable"),
        (json!(503), "source_unavailable"),
        (json!(429), "source_unavailable"),
        (json!({"shared":{"busy":[]}}), "source_unavailable"),
    ] {
        *p.calendar.lock().unwrap() = data;
        let (_, failed) = send(&s, CHAT, question(&id)).await;
        assert_eq!(failed["error"]["code"], code);
        assert!(failed.get("result").is_none() && !failed.to_string().contains("PRIVATE_ERROR"));
    }
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn invalid_windows_and_non_primary_calendars_are_rejected_before_dispatch() {
    let root = temp_root("calendar-invalid");
    let (s, p, id) = setup(&root).await;
    for (field, value) in [
        ("calendars", json!(["shared"])),
        ("calendars", json!(["primary", "other"])),
        ("timeZone", json!("Made/Up")),
        ("start", json!("2026-12-20T18:00:00+09:00")),
        ("end", json!("2027-02-20T12:00:00+09:00")),
        ("start", json!("2026-12-20T13:00:00+08:00")),
        ("start", json!("2026-12-20T13:00:00.123+09:00")),
        ("end", json!("2027-01-20T13:00:01+09:00")),
        ("minMinutes", json!(0)),
        ("url", json!("example.test")),
        ("attendees", json!(["blocked"])),
    ] {
        let mut q = question(&id);
        q["personalRead"]["args"][field] = value;
        let failed = send(&s, CHAT, q).await;
        assert_eq!(
            failed.1["error"]["code"], "invalid_personal_chat",
            "{field}"
        );
    }
    let mut gap = question(&id);
    gap["personalRead"]["args"] = json!({"timeZone":"America/New_York","calendars":["primary"],"start":"2026-03-08T02:30:00-05:00","end":"2026-03-08T04:00:00-04:00","minMinutes":30});
    assert_eq!(
        send(&s, CHAT, gap).await.0,
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert!(p.calls.lock().unwrap().is_empty());
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn midnight_and_dst_boundaries_use_elapsed_minutes() {
    let root = temp_root("calendar-dst");
    let (s, p, id) = setup(&root).await;
    *p.calendar.lock().unwrap() = json!({"primary":{"busy":[]}});
    for (start, end, min, found) in [
        (
            "2026-03-08T01:30:00-05:00",
            "2026-03-08T03:30:00-04:00",
            61,
            false,
        ),
        (
            "2026-03-08T01:30:00-05:00",
            "2026-03-08T03:30:00-04:00",
            60,
            true,
        ),
        (
            "2026-11-01T01:30:00-04:00",
            "2026-11-01T01:30:00-05:00",
            60,
            true,
        ),
        (
            "2026-05-01T23:30:00-04:00",
            "2026-05-02T00:30:00-04:00",
            60,
            true,
        ),
    ] {
        let mut q = question(&id);
        q["personalRead"]["args"] = json!({"timeZone":"America/New_York","calendars":["primary"],"start":start,"end":end,"minMinutes":min});
        let (code, answer) = send(&s, CHAT, q).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(
            answer["result"]["items"],
            if found {
                json!([{"start":start,"end":end}])
            } else {
                json!([])
            }
        );
    }
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn late_calendar_response_is_not_restored_by_reconnect_or_regrant() {
    for reconnect in [true, false] {
        let root = temp_root("calendar-late");
        let (s, p, id) = setup(&root).await;
        *p.calendar.lock().unwrap() = json!("pause");
        let change = async {
            p.entered.notified().await;
            let current = if reconnect {
                let (status, _) = support::http_req_with_bearer(
                    s.port(),
                    Method::DELETE,
                    &format!("/api/personal-connections/revoke/{id}"),
                    TOKEN,
                    None,
                )
                .await
                .unwrap();
                assert!(status.is_success());
                let (status, link) = connect_calendar(&s, "calendar", "cal").await;
                assert_eq!(status, StatusCode::OK);
                let next = link["connectionId"].as_str().unwrap().to_string();
                assert_ne!(next, id);
                assert_eq!(
                    send(&s, CHAT, question(&next)).await.0,
                    StatusCode::SERVICE_UNAVAILABLE
                );
                next
            } else {
                assert_eq!(
                    send(&s, GRANT, grant(&id, OP, false)).await.0,
                    StatusCode::OK
                );
                id.clone()
            };
            assert_eq!(
                send(&s, GRANT, grant(&current, OP, true)).await.0,
                StatusCode::OK
            );
            p.resume.notify_one();
            current
        };
        let read = send(&s, CHAT, question(&id));
        let ((status, body), current) =
            tokio::time::timeout(std::time::Duration::from_secs(12), async {
                tokio::join!(read, change)
            })
            .await
            .unwrap();
        assert_eq!(status, StatusCode::CONFLICT);
        assert_eq!(body["error"]["code"], "permission_changed");
        assert!(body.get("result").is_none());
        assert_eq!(p.calls.lock().unwrap().len(), 1);
        *p.calendar.lock().unwrap() = json!({"primary":{"busy":[]}});
        let (code, answer) = send(&s, CHAT, question(&current)).await;
        assert_eq!(code, StatusCode::OK);
        assert_eq!(answer["result"]["items"].as_array().unwrap().len(), 1);
        s.shutdown().await;
        fs::remove_dir_all(root).unwrap();
    }
}

#[test]
fn existing_mail_database_keeps_original_identity_after_calendar_upgrade() {
    use af_desk_db::DeskDb;
    let root = temp_root("calendar-db");
    let path = root.join("db.sqlite");
    let migrations = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&path, Some(&migrations)).unwrap();
    let owner = db.oauth_owner(true).unwrap();
    let id = db
        .link_personal_google(&owner, "legacy", "first", None, |_| Ok(()))
        .unwrap();
    let instance = db
        .google_source(&owner, "legacy", "gmail")
        .unwrap()
        .unwrap();
    db.with_write_tx(|tx| {
        tx.execute_batch(
            "DROP TRIGGER personal_source_reserved;
            DROP TRIGGER personal_source_cleanup;
            ALTER TABLE personal_oauth_sources RENAME TO sources_setup;
            CREATE TABLE personal_oauth_sources (
                connector TEXT PRIMARY KEY NOT NULL, kind TEXT NOT NULL CHECK(kind='gmail'),
                owner TEXT NOT NULL, binding TEXT NOT NULL, instance TEXT NOT NULL UNIQUE);
            INSERT INTO personal_oauth_sources SELECT * FROM sources_setup;
            DROP TABLE sources_setup;",
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);
    let db = DeskDb::open(&path, Some(&migrations)).unwrap();
    assert_eq!(
        db.google_source(&owner, "legacy", "gmail").unwrap(),
        Some(instance)
    );
    assert_eq!(db.oauth_link(&owner, "legacy", &id).unwrap().kind, "gmail");
    assert!(
        db.google_source(&owner, "legacy", "google_calendar")
            .is_err()
    );
    let cal = db
        .link_google_service(&owner, "cal", "google_calendar", "first", None, |_| Ok(()))
        .unwrap();
    assert!(db.revoke_personal_connection(&owner.account, &cal).unwrap());
    assert!(
        db.google_source(&owner, "cal", "google_calendar")
            .unwrap()
            .is_none()
    );
    assert!(db.oauth_link(&owner, "legacy", &id).is_ok());
    db.with_conn(|conn|{
        let broken:i64=conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check",[],|r|r.get(0))?;
        assert_eq!(broken,0);
        let dangling:i64=conn.query_row("SELECT COUNT(*) FROM sqlite_master WHERE instr(sql,'personal_oauth_mail_legacy')>0 OR instr(sql,'sources_setup')>0",[],|r|r.get(0))?;
        assert_eq!(dangling,0);
        Ok(())
    }).unwrap();
    drop(db);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn provider_revoke_can_require_reauthentication_for_related_mail() {
    let root = temp_root("calendar-revoke");
    let (s, p, id) = setup(&root).await;
    let mail = link(&s, "mail", "mail", false).await;
    let gmail = mail["connectionId"].as_str().unwrap();
    let unrelated = link(&s, "mail", "other", false).await;
    let other = unrelated["connectionId"].as_str().unwrap();
    for conn in [gmail, other] {
        assert_eq!(
            send(&s, GRANT, grant(conn, "mail.list", true)).await.0,
            StatusCode::OK
        );
    }
    let (status, preview) =
        post(&s, "calendar", "revoke-preview", json!({"connectionId":id})).await;
    assert_eq!(status, StatusCode::OK);
    let affected = preview["affected"].as_array().unwrap();
    assert_eq!(affected.len(), 2);
    for conn in [gmail, &id] {
        assert!(affected.iter().any(|item| item["connectionId"] == conn));
    }
    assert!(p.revocations.lock().unwrap().is_empty());
    let (status, revoked) = post(
        &s,
        "calendar",
        "revoke",
        json!({"connectionId":id,"previewId":preview["previewId"],"confirm":true}),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(revoked["remote"], "accepted");
    assert_eq!(*p.revocations.lock().unwrap(), [true]);
    let db = s.state().db.clone().unwrap();
    let owner = db.oauth_owner(false).unwrap();
    assert!(matches!(
        db.oauth_link(&owner, "calendar", &id),
        Err(af_desk_db::DbError::Conflict {
            code: "permission_changed",
            ..
        })
    ));
    assert!(db.oauth_link(&owner, "mail", gmail).is_ok());
    assert!(db.oauth_link(&owner, "mail", other).is_ok());
    let (code, denied) = send(&s, CHAT, question(&id)).await;
    assert_eq!(code, StatusCode::NOT_FOUND);
    assert_eq!(denied["error"]["code"], "personal_connection_not_found");
    assert!(denied.get("result").is_none());
    assert!(p.calls.lock().unwrap().is_empty());
    assert!(p.mail_calls.lock().unwrap().is_empty());
    let mut read = question(gmail);
    read["personalRead"]["operation"] = json!("mail.list");
    read["personalRead"]["args"] = json!({"mailbox":"INBOX","start":"2025-01-01T00:00:00+09:00","end":"2025-01-02T00:00:00+09:00","timeZone":"Asia/Seoul","limit":3,"search":"today"});
    let (code, answer) = send(&s, CHAT, read.clone()).await;
    assert_eq!(code, StatusCode::CONFLICT);
    assert_eq!(answer["error"]["code"], "reauth_required");
    assert!(answer.get("result").is_none());
    assert_eq!(*p.mail_calls.lock().unwrap(), [401]);
    read["personalRead"]["connectorId"] = json!(other);
    let (code, answer) = send(&s, CHAT, read).await;
    assert_eq!(code, StatusCode::OK);
    assert_eq!(answer["result"]["status"], "ok");
    assert_eq!(answer["result"]["items"], json!([]));
    assert_eq!(*p.mail_calls.lock().unwrap(), [401, 200]);
    assert_eq!(*p.revocations.lock().unwrap(), [true]);
    assert!(p.calls.lock().unwrap().is_empty());
    drop(db);
    s.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
