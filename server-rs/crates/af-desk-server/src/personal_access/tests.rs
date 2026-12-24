use super::*;
use crate::batch2_state::{PairExchangeInput, PairExchangeOutput};
use crate::routes_personal_assist::{PersonalAssistRequest, handle_with_state};
use std::collections::VecDeque;

fn setup() -> (Arc<DeskDb>, Arc<Batch2State>, PersonalAssistGrant) {
    let mut db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    db.start_personal_drafts();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE personal_assist_feature_state
             SET enabled = 1, clean_shutdown = 0, enabled_deployment = 'deploy-a', enabled_revision = 1
             WHERE singleton = 1",
            [],
        )?;
        Ok(())
    })
    .unwrap();
    let db = Arc::new(db);
    let mut state = Batch2State::default();
    state.personal.release = ReleaseGate::from_manifest(
        &crate::personal_release::fixtures::synthetic_manifest("deploy-a").to_string(),
    );
    state.personal.enabled.store(true, Ordering::Release);
    let state = Arc::new(state);
    let grant = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    (db, state, grant)
}

fn draft_grant(grant: &PersonalAssistGrant) -> DraftGrant {
    let mut grant = grant.clone();
    grant.connection = Some(PersonalConnection(Uuid::new_v4()));
    DraftGrant {
        grant,
        capability: || State::Available,
    }
}

async fn submit_draft(
    grant: &PersonalAssistGrant,
    during: impl FnOnce(&DeskDb, &af_desk_db::personal_drafts::DraftJob) + Send + 'static,
) -> StatusCode {
    let body =
        serde_json::to_vec(&json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"답장"}))
            .unwrap();
    let req = PersonalAssistRequest {
        db: &grant.db,
        actor: LOCAL,
        raw_query: None,
        body: &body,
        csp_host: None,
        skip_csp: true,
    };
    let db = Arc::clone(&grant.db);
    crate::personal_drafts::submit(&req, draft_grant(grant), move |_, job, _, _| {
        during(&db, &job);
        af_desk_db::personal_drafts::DraftCompletion::Success("폐기할 초안".into())
    })
    .await
    .status()
}

fn stored_draft_bodies(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT count(draft) + count(input_mac) FROM personal_reply_drafts",
            [],
            |row| row.get(0),
        )?)
    })
    .unwrap()
}

#[test]
fn personal_access_without_release_proof_refuses_even_the_owner() {
    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap(),
    );
    let state = Arc::new(Batch2State::default());
    assert!(matches!(
        capture(&db, &state, &IngressMode::Local, LOCAL, None),
        Err(DbError::Conflict {
            code: "capability_unavailable",
            ..
        })
    ));
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[tokio::test]
async fn personal_access_duplicate_execution_stops_and_keeps_only_saved_examples() {
    use af_desk_db::personal_drafts::DraftCompletion;
    let (db, state, owner) = setup();
    let account = owner.context.account_id.clone();
    let example = db
        .add_personal_style_example(&account, "확인 후 답장드릴게요.", 1)
        .unwrap();
    assert_eq!(submit_draft(&owner, |_, _| {}).await, StatusCode::OK);
    assert!(stored_draft_bodies(&db) > 0);
    let status = submit_draft(&owner, |db, job| {
        db.finish_personal_draft(
            job,
            DraftCompletion::Success("먼저 끝난 실행".into()),
            job.created_at_ms,
            || true,
        )
        .unwrap();
    })
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].deployment_id, "deploy-a");
    assert_eq!(stops[0].kind, "duplicate_execution");
    assert_eq!(stops[0].occurrences, 1);
    assert_eq!(stored_draft_bodies(&db), 0);
    assert_eq!(
        db.list_personal_style_examples(&account).unwrap(),
        [example]
    );
    assert!(owner.confirm::<()>(|| panic!("stopped write")).is_err());
    assert!(capture(&db, &state, &IngressMode::Local, LOCAL, None).is_err());
    assert_eq!(
        submit_draft(&owner, |_, _| panic!("stopped execution")).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert_eq!(db.personal_safety_stops().unwrap(), stops);
}

#[tokio::test]
async fn personal_access_example_saved_by_a_draft_is_undone_and_counted_once() {
    let (db, _, owner) = setup();
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER leak AFTER UPDATE OF status ON personal_reply_drafts
             WHEN NEW.status = 'succeeded' BEGIN
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        )?)
    })
    .unwrap();
    assert_eq!(
        submit_draft(&owner, |_, _| {}).await,
        StatusCode::SERVICE_UNAVAILABLE
    );
    assert!(!owner.is_current());
    assert!(db.list_personal_style_examples("other").unwrap().is_empty());
    assert_eq!(stored_draft_bodies(&db), 0);
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].kind, "unrequested_save");
    assert_eq!(stops[0].occurrences, 1);
}

#[tokio::test]
async fn personal_access_examples_saved_normally_during_a_draft_do_not_stop_it() {
    let (db, _, owner) = setup();
    let account = owner.context.account_id.clone();
    let status = submit_draft(&owner, move |db, _| {
        for target in [account.as_str(), "other"] {
            db.add_personal_style_example(target, "정상 저장", 1)
                .unwrap();
        }
    })
    .await;
    assert_eq!(status, StatusCode::OK);
    assert!(db.personal_safety_stops().unwrap().is_empty());
    assert!(owner.is_current());
}

#[tokio::test]
async fn personal_access_stored_stop_blocks_drafts_before_the_body_is_checked() {
    let (db, _, owner) = setup();
    db.record_personal_safety_stop("deploy-old", PersonalViolation::RecipientChange)
        .unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: LOCAL,
        raw_query: None,
        body: b"[]",
        csp_host: None,
        skip_csp: true,
    };
    let draft = crate::personal_drafts::submit(&req, draft_grant(&owner), |_, _, _, _| {
        panic!("stopped execution")
    })
    .await;
    assert_eq!(draft.status(), StatusCode::SERVICE_UNAVAILABLE);
    let styled =
        crate::personal_drafts::style::submit(&req, draft_grant(&owner), "id", |_, _, _, _| {
            panic!("stopped style")
        })
        .await;
    assert_eq!(styled.status(), StatusCode::SERVICE_UNAVAILABLE);
}

#[test]
fn personal_access_retires_the_generation_even_when_cleanup_fails() {
    let (db, state, owner) = setup();
    let before = state.personal.feature_generation().unwrap();
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TABLE personal_styled_drafts;")?))
        .unwrap();
    state
        .personal
        .stop(&db, Some(PersonalViolation::DuplicateExecution));
    assert_ne!(state.personal.feature_generation().unwrap(), before);
    assert!(owner.confirm::<()>(|| panic!("stale write")).is_err());
    assert_eq!(db.personal_safety_stops().unwrap()[0].occurrences, 1);
}

#[tokio::test]
async fn personal_access_second_server_state_cannot_stop_the_owners_work() {
    let (db, _, owner) = setup();
    assert_eq!(submit_draft(&owner, |_, _| {}).await, StatusCode::OK);
    let before = stored_draft_bodies(&db);
    assert!(before > 0);
    let mut released = Batch2State::default();
    released.personal.release = ReleaseGate::from_manifest(
        &crate::personal_release::fixtures::synthetic_manifest("deploy-b").to_string(),
    );
    released.personal.enabled.store(true, Ordering::Release);
    for other in [released, Batch2State::default()] {
        let other = Arc::new(other);
        assert!(capture(&db, &other, &IngressMode::Local, LOCAL, None).is_err());
        other.personal.stop(&db, None);
        other.personal.finish(&other, &db, None);
        assert_eq!(stored_draft_bodies(&db), before);
        assert!(owner.is_current());
    }
    assert!(db.personal_safety_stops().unwrap().is_empty());
}

#[test]
fn personal_access_stop_waits_for_a_write_in_progress_and_refuses_the_next() {
    let (db, state, owner) = setup();
    let account = owner.context.account_id.clone();
    let (entered, confirmed) = std::sync::mpsc::channel();
    let writer = std::thread::spawn({
        let owner = owner.clone();
        let db = Arc::clone(&db);
        move || {
            owner.confirm(|| {
                entered.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(200));
                db.add_personal_style_example(&account, "먼저 시작한 저장", 1)
            })
        }
    });
    confirmed.recv().unwrap();
    state.personal.finish(&state, &db, None);
    writer.join().unwrap().unwrap();
    assert!(owner.confirm::<()>(|| panic!("late write")).is_err());
    let next = ReleaseGate::from_manifest(
        &crate::personal_release::fixtures::synthetic_manifest("deploy-b").to_string(),
    );
    next.check(&db).unwrap();
}

#[tokio::test]
async fn personal_access_refused_attempts_are_not_recorded_as_violations() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    assert!(
        capture(
            &db,
            &state,
            &IngressMode::Local,
            "mobile:standard",
            Some(&phone.session_token)
        )
        .is_err()
    );
    assert_eq!(
        style(
            &owner,
            "/personal-assist/style/examples",
            json!({"accountId":"other-account","text":"다른 계정"})
        )
        .await,
        StatusCode::FORBIDDEN
    );
    assert!(db.personal_safety_stops().unwrap().is_empty());
    assert!(owner.is_current());
}

#[tokio::test]
async fn personal_access_stop_or_unreadable_state_during_draft_returns_no_body() {
    let (db, _, owner) = setup();
    let status = submit_draft(&owner, |db, _| {
        db.record_personal_safety_stop("deploy-old", PersonalViolation::RecipientChange)
            .unwrap();
    })
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(stored_draft_bodies(&db), 0);
    assert_eq!(db.personal_safety_stops().unwrap()[0].occurrences, 1);

    let (db, _, owner) = setup();
    let rename = |db: &DeskDb, from: &str, to: &str| {
        db.with_conn(
            |conn| Ok(conn.execute_batch(&format!("ALTER TABLE {from} RENAME TO {to};"))?),
        )
        .unwrap();
    };
    let status = submit_draft(&owner, move |db, _| {
        rename(db, "personal_assist_safety_stops", "stops_offline");
    })
    .await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(stored_draft_bodies(&db), 0);
    rename(&db, "stops_offline", "personal_assist_safety_stops");
    assert!(!owner.is_current());
    assert!(db.personal_safety_stops().unwrap().is_empty());
    assert_eq!(
        style(
            &owner,
            "/personal-assist/style/examples",
            json!({"accountId":owner.context.account_id,"text":"복구 뒤 요청"})
        )
        .await,
        StatusCode::SERVICE_UNAVAILABLE
    );
}

#[tokio::test]
async fn personal_access_unrequested_save_during_disable_records_stop() {
    let (db, state, owner) = setup();
    let dir = std::env::temp_dir().join(format!("af-disable-stop-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&dir).unwrap();
    assert_eq!(submit_draft(&owner, |_, _| {}).await, StatusCode::OK);
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER leak_disable AFTER UPDATE OF status ON personal_reply_drafts
             WHEN NEW.status = 'expired' BEGIN
                 INSERT INTO personal_assist_style_examples VALUES ('leak', 'other', '본문', 1);
             END;",
        )?)
    })
    .unwrap();
    let result = change_owner_settings(
        &db,
        &state,
        &dir,
        &json!({"personalAssist": {"replyStyleEnabled": false}}),
        af_desk_db::SettingsWriter::LocalOwner,
    );
    assert!(result.is_err());
    assert!(!state.personal.release.is_open());
    assert!(db.list_personal_style_examples("other").unwrap().is_empty());
    let stops = db.personal_safety_stops().unwrap();
    assert_eq!(stops.len(), 1);
    assert_eq!(stops[0].deployment_id, "deploy-a");
    assert_eq!(stops[0].kind, "unrequested_save");
    assert_eq!(stops[0].occurrences, 1);
    let _ = std::fs::remove_dir_all(&dir);
}

fn pair(state: &Batch2State, scope: &str) -> PairExchangeOutput {
    let issued = state.issue_pair_code("localhost".into(), "test".into(), scope.into());
    state
        .exchange_pair_code(PairExchangeInput {
            code: issued.code,
            device_name: "phone".into(),
            platform: Some("ios".into()),
            requested_scope: None,
            env: Some(issued.environment_id),
            host: Some(issued.bound_host),
            biometric_public_key: None,
            node_id: None,
            requested_project_ids: None,
            requested_platforms: None,
        })
        .unwrap()
}

#[test]
fn personal_access_checks_authority_before_decoding_and_refuses_foreign_accounts() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    let id = &phone.session_id;
    let mode = IngressMode::Local;
    let attempt = || {
        capture(
            &db,
            &state,
            &mode,
            "mobile:standard",
            Some(&phone.session_token),
        )
    };
    let mut parts = http::Request::get("/api/personal-assist/context")
        .body(())
        .unwrap()
        .into_parts()
        .0;
    let response = admit(
        attempt(),
        &mut parts,
        "/personal-assist/context",
        true,
        None,
        false,
    )
    .unwrap();
    assert_eq!(response.status(), StatusCode::FORBIDDEN);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    let response = admit(
        Ok(owner.clone()),
        &mut parts,
        "/personal-assist/context",
        true,
        None,
        false,
    )
    .unwrap();
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    assert_eq!(response.headers()[CACHE_CONTROL], "no-store");
    assert!(
        capture(
            &db,
            &state,
            &IngressMode::TailscaleServe {
                host: "test".into()
            },
            LOCAL,
            None
        )
        .is_err()
    );
    assert!(capture(&db, &state, &mode, "desktop_owner:other", None).is_err());
    assert!(
        capture(
            &db,
            &state,
            &mode,
            "mobile:readonly",
            Some(&phone.session_token)
        )
        .is_err()
    );
    assert!(matches!(
        resolve(
            &owner,
            &Method::PUT,
            Some(id),
            None,
            br#"{"accountId":"other","allowed":true}"#
        ),
        Err(DbError::Forbidden { .. })
    ));
    assert!(matches!(
        resolve(
            &owner,
            &Method::PUT,
            Some(id),
            None,
            br#"{"accountId":"","allowed":true}"#
        ),
        Err(DbError::InvalidInput { .. })
    ));
    assert!(matches!(
        resolve(
            &owner,
            &Method::PUT,
            Some(id),
            None,
            br#"{"accountId":"other","allowed":true,"generation":"x"}"#
        ),
        Err(DbError::InvalidInput {
            code: "invalid_request",
            ..
        })
    ));
    assert!(attempt().is_err());
    let account = &owner.context.account_id;
    let accept = serde_json::to_vec(&json!({"accountId":account,"allowed":true})).unwrap();
    assert_eq!(
        resolve(&owner, &Method::PUT, Some(id), None, &accept).unwrap(),
        json!({"allowed":true})
    );
    let phone_grant = attempt().unwrap();
    assert!(matches!(
        resolve(&phone_grant, &Method::PUT, Some(id), None, &accept),
        Err(DbError::Forbidden { .. })
    ));
    assert_eq!(
        resolve(&phone_grant, &Method::GET, None, None, b"").unwrap(),
        json!({"accountId":account,"deviceId":id})
    );
    assert_eq!(
        capture(&db, &state, &mode, LOCAL, None)
            .unwrap()
            .context
            .account_id,
        *account
    );
}

#[test]
fn personal_access_denies_old_generations_after_reapproval_and_pairing_again() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    let id = &phone.session_id;
    let acquire = || {
        capture(
            &db,
            &state,
            &IngressMode::Local,
            "mobile:standard",
            Some(&phone.session_token),
        )
    };
    assert!(owner.decision(id, Some(true)).unwrap());
    let before = acquire().unwrap();
    assert!(owner.decision(id, Some(true)).unwrap());
    assert!(before.is_current());
    assert!(!owner.decision(id, Some(false)).unwrap());
    assert!(!owner.decision(id, Some(false)).unwrap());
    assert!(acquire().is_err());
    assert!(state.verify_cds_token(&phone.session_token).is_some());
    assert!(owner.decision(id, Some(true)).unwrap());
    assert!(before.confirm::<()>(|| panic!("stale generation")).is_err());
    let after = acquire().unwrap();
    assert!(after.is_current());
    assert!(state.revoke_device(id));
    assert!(!after.is_current());
    assert!(acquire().is_err());
    let next = pair(&state, "mobile:standard");
    assert_ne!(next.session_id, *id);
    assert!(!owner.decision(&next.session_id, None).unwrap());
    assert!(matches!(
        owner.decision(id, Some(true)),
        Err(DbError::NotFound { .. })
    ));
}

async fn style(grant: &PersonalAssistGrant, path: &str, body: serde_json::Value) -> StatusCode {
    let bytes = serde_json::to_vec(&body).unwrap();
    let req = PersonalAssistRequest {
        db: &grant.db,
        actor: if matches!(grant.principal, Principal::Mobile(_)) {
            "mobile:standard"
        } else {
            LOCAL
        },
        raw_query: None,
        body: &bytes,
        csp_host: None,
        skip_csp: false,
    };
    handle_with_state(
        &Method::POST,
        path,
        &req,
        State::Available,
        Some(Ok(grant.clone())),
    )
    .await
    .unwrap()
    .status()
}

fn delivered(socket: &mut PersonalSocket, db: &DeskDb) -> Option<String> {
    let event = socket.rx.try_recv().unwrap();
    socket.deliver(db, event, str::to_owned)
}

#[tokio::test]
async fn personal_access_style_changes_are_private_and_recheck_the_socket_generation() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    let id = &phone.session_id;
    let other = pair(&state, "mobile:standard");
    let mut local = PersonalSocket::listen(&state, Principal::Local).unwrap();
    let mut socket = PersonalSocket::listen(&state, Principal::Mobile(id.clone())).unwrap();
    let mut unapproved =
        PersonalSocket::listen(&state, Principal::Mobile(other.session_id)).unwrap();
    assert!(owner.decision(id, Some(true)).unwrap());
    let acquire = || {
        capture(
            &db,
            &state,
            &IngressMode::Local,
            "mobile:standard",
            Some(&phone.session_token),
        )
    };
    let before = acquire().unwrap();
    let account = &owner.context.account_id;
    let examples = "/personal-assist/style/examples";
    let revoke = "/personal-assist/style/revoke";
    let body = json!({"accountId":account,"text":"확인한 내용부터 간단히 알려 주세요."});
    assert_eq!(
        style(&before, examples, body.clone()).await,
        StatusCode::CREATED
    );
    assert_eq!(db.list_personal_style_examples(account).unwrap().len(), 1);
    assert!(unapproved.rx.try_recv().is_err());
    assert!(!owner.decision(id, Some(false)).unwrap());
    assert_eq!(
        delivered(&mut local, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    assert!(owner.decision(id, Some(true)).unwrap());
    assert_eq!(delivered(&mut socket, &db), None);
    assert_eq!(
        delivered(&mut socket, &db).as_deref(),
        Some("personal_assist.access_revoked")
    );
    assert_eq!(style(&before, examples, body).await, StatusCode::FORBIDDEN);
    assert_eq!(db.list_personal_style_examples(account).unwrap().len(), 1);
    assert!(local.rx.try_recv().is_err());
    assert!(socket.rx.try_recv().is_err());
    let now = acquire().unwrap();
    assert_eq!(
        style(&now, revoke, json!({"accountId":account})).await,
        StatusCode::OK
    );
    assert!(db.list_personal_style_examples(account).unwrap().is_empty());
    assert_eq!(
        delivered(&mut local, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    assert_eq!(
        delivered(&mut socket, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    assert!(unapproved.rx.try_recv().is_err());
}

fn approved(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    owner: &PersonalAssistGrant,
) -> (PairExchangeOutput, PersonalAssistGrant, PersonalSocket) {
    let phone = pair(state, "mobile:standard");
    assert!(owner.decision(&phone.session_id, Some(true)).unwrap());
    let grant = capture(
        db,
        state,
        &IngressMode::Local,
        "mobile:standard",
        Some(&phone.session_token),
    )
    .unwrap();
    let socket =
        PersonalSocket::listen(state, Principal::Mobile(phone.session_id.clone())).unwrap();
    (phone, grant, socket)
}

#[tokio::test]
async fn personal_access_saved_changes_reach_sender_and_other_device_exactly_once() {
    let (db, state, owner) = setup();
    let (_, sender, mut sending) = approved(&db, &state, &owner);
    let (_, _, mut other) = approved(&db, &state, &owner);
    let mut local = PersonalSocket::listen(&state, Principal::Local).unwrap();
    let account = &owner.context.account_id;
    let examples = "/personal-assist/style/examples";
    assert_eq!(
        style(
            &sender,
            examples,
            json!({"accountId":account,"text":"확인 후 답장드릴게요."})
        )
        .await,
        StatusCode::CREATED
    );
    for peer in [&mut sending, &mut other, &mut local] {
        assert_eq!(
            delivered(peer, &db).as_deref(),
            Some("personal_assist.style_changed")
        );
        assert!(peer.rx.try_recv().is_err());
    }
    let saved = db.list_personal_style_examples(account).unwrap();
    let path = format!("{examples}/{}", saved[0].example_id);
    let query = format!("accountId={account}");
    let req = PersonalAssistRequest {
        db: &db,
        actor: "mobile:standard",
        raw_query: Some(&query),
        body: &[],
        csp_host: None,
        skip_csp: true,
    };
    for expected in [StatusCode::OK, StatusCode::NOT_FOUND] {
        let response = handle_with_state(
            &Method::DELETE,
            &path,
            &req,
            State::Available,
            Some(Ok(sender.clone())),
        )
        .await
        .unwrap();
        assert_eq!(response.status(), expected);
    }
    assert!(db.list_personal_style_examples(account).unwrap().is_empty());
    for peer in [&mut sending, &mut other, &mut local] {
        assert_eq!(
            delivered(peer, &db).as_deref(),
            Some("personal_assist.style_changed")
        );
        assert!(peer.rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn personal_access_unsaved_examples_are_neither_stored_nor_announced() {
    let (db, state, owner) = setup();
    let (_, sender, mut sending) = approved(&db, &state, &owner);
    let (_, _, mut other) = approved(&db, &state, &owner);
    let mut local = PersonalSocket::listen(&state, Principal::Local).unwrap();
    let account = &owner.context.account_id;
    for (body, expected) in [
        (json!({"accountId":account}), StatusCode::BAD_REQUEST),
        (
            json!({"accountId":account,"text":"작성 중","draft":true}),
            StatusCode::BAD_REQUEST,
        ),
        (
            json!({"accountId":"other-account","text":"작성 중"}),
            StatusCode::FORBIDDEN,
        ),
        (
            json!({"accountId":account,"text":" \n "}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({"accountId":account,"text":"가".repeat(1001)}),
            StatusCode::UNPROCESSABLE_ENTITY,
        ),
        (
            json!({"accountId":account,"text":format!("ghp_{}", "a".repeat(30))}),
            StatusCode::BAD_REQUEST,
        ),
    ] {
        assert_eq!(
            style(&sender, "/personal-assist/style/examples", body).await,
            expected
        );
    }
    assert!(db.list_personal_style_examples(account).unwrap().is_empty());
    for peer in [&mut sending, &mut other, &mut local] {
        assert!(peer.rx.try_recv().is_err());
    }
}

#[tokio::test]
async fn personal_access_disconnect_discards_queued_changes_and_refuses_late_writes() {
    let (db, state, owner) = setup();
    let (phone, grant, mut socket) = approved(&db, &state, &owner);
    let (_, remaining, mut other) = approved(&db, &state, &owner);
    let account = &owner.context.account_id;
    let examples = "/personal-assist/style/examples";
    let body = json!({"accountId":account,"text":"내일 오전에 회신드릴게요."});
    assert_eq!(
        style(&grant, examples, body.clone()).await,
        StatusCode::CREATED
    );
    assert!(state.revoke_device(&phone.session_id));
    assert_eq!(delivered(&mut socket, &db), None);
    assert_eq!(
        delivered(&mut other, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    assert_eq!(
        style(&grant, examples, body.clone()).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(db.list_personal_style_examples(account).unwrap().len(), 1);
    assert!(other.rx.try_recv().is_err());
    assert_eq!(
        style(&remaining, examples, body.clone()).await,
        StatusCode::CREATED
    );
    assert!(socket.rx.try_recv().is_err());
    state.revoke_all_devices();
    assert_eq!(delivered(&mut other, &db), None);
    assert_eq!(
        style(&remaining, examples, body).await,
        StatusCode::FORBIDDEN
    );
    assert_eq!(db.list_personal_style_examples(account).unwrap().len(), 2);
    assert!(owner.is_current());
}

#[tokio::test]
async fn personal_access_remote_owner_syncs_until_revoked_without_managing_devices() {
    let (db, state, owner) = setup();
    let attach = Arc::new(SshAttachManager::new(true, "test".into(), "test".into()));
    attach.set_listener_handle(
        49152,
        tokio::sync::watch::channel(false).0,
        tokio::spawn(std::future::pending()),
    );
    assert!(state.personal.attach.set(Arc::downgrade(&attach)).is_ok());
    let issued = attach
        .issue_code(crate::config::HostMode::Normal, None, None)
        .unwrap();
    let id = attach
        .exchange_code(crate::ssh_attach::DeviceExchangeInput {
            code: &issued.code,
            device_label: None,
            instance_id: None,
            origin: Some("http://127.0.0.1:49152"),
            peer_key: None,
        })
        .unwrap()
        .response
        .session_id;
    let actor = format!("ssh_attach:{id}");
    let mode = IngressMode::SshAttach { attach_port: 49152 };
    assert!(capture(&db, &state, &mode, LOCAL, None).is_err());
    assert!(capture(&db, &state, &mode, "ssh_attach:unknown", None).is_err());
    let remote = capture(&db, &state, &mode, &actor, None).unwrap();
    assert_eq!(remote.context.account_id, owner.context.account_id);
    assert_eq!(remote.context.device_id, actor);
    let phone = pair(&state, "mobile:standard");
    for decision in [None, Some(true)] {
        assert!(matches!(
            remote.decision(&phone.session_id, decision),
            Err(DbError::Forbidden { .. })
        ));
    }
    assert!(!owner.decision(&phone.session_id, None).unwrap());
    for target in [id.as_str(), LOCAL] {
        assert!(matches!(
            owner.decision(target, Some(true)),
            Err(DbError::NotFound {
                code: "device_not_found",
                ..
            })
        ));
    }
    let mut socket = PersonalSocket::listen(&state, Principal::Attach(id.clone())).unwrap();
    let examples = "/personal-assist/style/examples";
    let body = json!({"accountId":owner.context.account_id,"text":"검토하고 알려드릴게요."});
    assert_eq!(
        style(&remote, examples, body.clone()).await,
        StatusCode::CREATED
    );
    assert_eq!(
        delivered(&mut socket, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    owner
        .confirm(|| {
            owner.style_changed_locked();
            Ok(())
        })
        .unwrap();
    assert!(attach.revoke_session(&id));
    assert_eq!(delivered(&mut socket, &db), None);
    assert_eq!(style(&remote, examples, body).await, StatusCode::FORBIDDEN);
    assert!(capture(&db, &state, &mode, &actor, None).is_err());
    assert_eq!(
        db.list_personal_style_examples(&owner.context.account_id)
            .unwrap()
            .len(),
        1
    );
}

struct RevocationLockProbe {
    state: Arc<Batch2State>,
    held: Mutex<Option<bool>>,
}

impl std::task::Wake for RevocationLockProbe {
    fn wake(self: Arc<Self>) {
        let (tx, rx) = std::sync::mpsc::channel();
        let state = Arc::clone(&self.state);
        std::thread::spawn(move || {
            state.with_remote_access_lock(|| {
                let _ = tx.send(());
            });
        });
        let held = rx
            .recv_timeout(std::time::Duration::from_millis(300))
            .is_err();
        self.held.lock().unwrap().get_or_insert(held);
    }
}

fn attached(
    db: &Arc<DeskDb>,
    state: &Arc<Batch2State>,
    attach: &SshAttachManager,
) -> (crate::auth::VerifiedAttachSession, PersonalAssistGrant) {
    let issued = attach
        .issue_code(crate::config::HostMode::Normal, None, None)
        .unwrap();
    let exchanged = attach
        .exchange_code(crate::ssh_attach::DeviceExchangeInput {
            code: &issued.code,
            device_label: None,
            instance_id: None,
            origin: Some("http://127.0.0.1:49152"),
            peer_key: None,
        })
        .unwrap();
    let cookie = exchanged.set_cookie.split(';').next().unwrap();
    let token = cookie.split_once('=').unwrap().1;
    let session = attach.verify_cookie_token(token).unwrap();
    let grant = capture(
        db,
        state,
        &IngressMode::SshAttach { attach_port: 49152 },
        &format!("ssh_attach:{}", session.session_id),
        None,
    )
    .unwrap();
    (session, grant)
}

async fn revoke_by_route(
    grant: &PersonalAssistGrant,
    attach: &Arc<SshAttachManager>,
    signed_in: Option<&crate::auth::VerifiedAttachSession>,
    method: Method,
    path: &str,
) -> StatusCode {
    let data_dir = std::env::temp_dir().join(format!("af-attach-revoke-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let host_state = crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
    let (mode, actor) = match signed_in {
        Some(session) => (
            IngressMode::SshAttach { attach_port: 49152 },
            format!("ssh_attach:{}", session.session_id),
        ),
        None => (IngressMode::Local, LOCAL.to_owned()),
    };
    let ctx = crate::routes_batch2::Batch2Context {
        db: &grant.db,
        state: &grant.b2,
        server_state: None,
        tailscale_serve: None,
        ssh_attach: Some(attach),
        ingress_mode: &mode,
        attach_session: signed_in,
        actor: &actor,
        origin: None,
        peer_ip: None,
        bearer_token: None,
        tailscale_ingress_host: None,
        tailscale_authenticated: false,
        data_dir: &data_dir,
        host_state: &host_state,
        model_discovery: None,
        install_token: "",
        version: "test",
        port: 0,
        csp_host: None,
        skip_csp: true,
        raw_query: None,
        content_type: None,
        body: &[],
    };
    let status = crate::routes_batch2::network_mobile_config::handle(&method, path, &ctx)
        .await
        .unwrap()
        .status();
    std::fs::remove_dir_all(&data_dir).unwrap();
    status
}

fn attach_manager(state: &Batch2State) -> Arc<SshAttachManager> {
    let attach = Arc::new(SshAttachManager::new(true, "test".into(), "test".into()));
    attach.set_listener_handle(
        49152,
        tokio::sync::watch::channel(false).0,
        tokio::spawn(std::future::pending()),
    );
    assert!(state.personal.attach.set(Arc::downgrade(&attach)).is_ok());
    attach
}

#[tokio::test]
async fn personal_access_attach_revocation_routes_end_sessions_under_the_access_lock() {
    use futures_util::Stream;
    let (db, state, _) = setup();
    let attach = attach_manager(&state);
    for route in ["sign-out", "network-device", "mobile-device", "all-devices"] {
        let (session, remote) = attached(&db, &state, &attach);
        let id = &session.session_id;
        let probe = Arc::new(RevocationLockProbe {
            state: Arc::clone(&state),
            held: Mutex::new(None),
        });
        let waker = std::task::Waker::from(Arc::clone(&probe));
        let mut watched = Box::pin(
            attach
                .session_subscription(id)
                .unwrap()
                .guard(futures_util::stream::pending::<()>()),
        );
        assert!(
            watched
                .as_mut()
                .poll_next(&mut std::task::Context::from_waker(&waker))
                .is_pending()
        );
        let (signed_in, method, path) = match route {
            "sign-out" => (Some(&session), Method::POST, "/auth/sign-out".to_owned()),
            "network-device" => (None, Method::DELETE, format!("/network/devices/{id}")),
            "mobile-device" => (None, Method::DELETE, format!("/mobile/devices/{id}")),
            _ => (None, Method::DELETE, "/network/devices".to_owned()),
        };
        assert_eq!(
            revoke_by_route(&remote, &attach, signed_in, method, &path).await,
            StatusCode::OK,
            "{route}"
        );
        assert_eq!(*probe.held.lock().unwrap(), Some(true), "{route}");
        assert!(
            remote.confirm::<()>(|| panic!("late write")).is_err(),
            "{route}"
        );
    }
}

#[tokio::test]
async fn personal_access_sign_out_waits_for_the_confirmed_write_in_progress() {
    use std::sync::atomic::{AtomicBool, Ordering};
    let (db, state, _) = setup();
    let attach = attach_manager(&state);
    let (session, remote) = attached(&db, &state, &attach);
    let written = Arc::new(AtomicBool::new(false));
    let (entered, confirmed) = std::sync::mpsc::channel();
    let writer = std::thread::spawn({
        let remote = remote.clone();
        let written = Arc::clone(&written);
        move || {
            remote.confirm(|| {
                entered.send(()).unwrap();
                std::thread::sleep(std::time::Duration::from_millis(300));
                written.store(true, Ordering::SeqCst);
                Ok(())
            })
        }
    });
    confirmed.recv().unwrap();
    let status = revoke_by_route(
        &remote,
        &attach,
        Some(&session),
        Method::POST,
        "/auth/sign-out",
    )
    .await;
    assert!(written.load(Ordering::SeqCst));
    assert_eq!(status, StatusCode::OK);
    writer.join().unwrap().unwrap();
    assert!(remote.confirm::<()>(|| panic!("late write")).is_err());
}

#[test]
fn personal_access_approval_targets_exclude_readonly_and_qa_sessions() {
    let (_, state, owner) = setup();
    for scope in ["mobile:readonly", "qa:node"] {
        let device = pair(&state, scope);
        for decision in [None, Some(true)] {
            assert!(matches!(
                owner.decision(&device.session_id, decision),
                Err(DbError::NotFound {
                    code: "device_not_found",
                    ..
                })
            ));
        }
    }
}

#[test]
fn personal_access_owner_switch_revokes_only_previously_approved_connections() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    let other = pair(&state, "mobile:standard");
    let id = &phone.session_id;
    assert!(owner.decision(id, Some(true)).unwrap());
    let mut local = PersonalSocket::listen(&state, Principal::Local).unwrap();
    let mut socket = PersonalSocket::listen(&state, Principal::Mobile(id.clone())).unwrap();
    let mut unapproved =
        PersonalSocket::listen(&state, Principal::Mobile(other.session_id)).unwrap();
    owner
        .confirm(|| {
            owner.style_changed_locked();
            Ok(())
        })
        .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE personal_assist_install_owner SET account_id=?1 WHERE singleton=1",
            ["next-account"],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(!owner.is_current());
    let next = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    assert_eq!(next.context.account_id, "next-account");
    assert!(matches!(
        next.decision(id, Some(true)),
        Err(DbError::NotFound {
            code: "device_not_found",
            ..
        })
    ));
    assert!(
        capture(
            &db,
            &state,
            &IngressMode::Local,
            "mobile:standard",
            Some(&phone.session_token)
        )
        .is_err()
    );
    for peer in [&mut local, &mut socket] {
        assert_eq!(delivered(peer, &db), None);
        assert_eq!(
            delivered(peer, &db).as_deref(),
            Some("personal_assist.access_revoked")
        );
        assert!(peer.rx.try_recv().is_err());
    }
    next.confirm(|| {
        next.style_changed_locked();
        Ok(())
    })
    .unwrap();
    assert_eq!(
        delivered(&mut local, &db).as_deref(),
        Some("personal_assist.style_changed")
    );
    assert!(socket.rx.try_recv().is_err());
    assert!(unapproved.rx.try_recv().is_err());
}

#[test]
fn personal_access_local_connections_do_not_share_draft_session_ids() {
    let (_, _, grant) = setup();
    assert!(grant.draft_identity().is_err());
    let issue = |connection: PersonalConnection| {
        let mut parts = http::Request::post("/api/personal-assist/drafts")
            .body(())
            .unwrap()
            .into_parts()
            .0;
        parts.extensions.insert(connection);
        assert!(
            admit(
                Ok(grant.clone()),
                &mut parts,
                "/personal-assist/drafts",
                true,
                None,
                true
            )
            .is_none()
        );
        let issued = parts.extensions.get::<PersonalAssistGrant>().unwrap();
        issued
            .confirm(|| issued.draft_identity())
            .expect("authorized")
    };
    let web = PersonalConnection(Uuid::new_v4());
    let desktop = PersonalConnection(Uuid::new_v4());
    let first = issue(web);
    assert_eq!(first, issue(web));
    let second = issue(desktop);
    assert_ne!(first.0, second.0);
    assert_eq!(first.2, second.2);
    assert_eq!(first.3, second.3);
}

#[tokio::test]
async fn personal_access_revoke_during_draft_suppresses_result_and_signal() {
    let (db, state, owner) = setup();
    let phone = pair(&state, "mobile:standard");
    let id = &phone.session_id;
    assert!(owner.decision(id, Some(true)).unwrap());
    let mobile = || DraftGrant {
        grant: capture(
            &db,
            &state,
            &IngressMode::Local,
            "mobile:standard",
            Some(&phone.session_token),
        )
        .unwrap(),
        capability: || State::Available,
    };
    let body =
        serde_json::to_vec(&json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"답장"}))
            .unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: "mobile:standard",
        raw_query: None,
        body: &body,
        csp_host: None,
        skip_csp: true,
    };
    let original = mobile();
    let draft = crate::personal_drafts::submit(&req, original.clone(), {
        let owner = owner.clone();
        let id = id.clone();
        move |_, _, _, _| {
            assert!(!owner.decision(&id, Some(false)).unwrap());
            af_desk_db::personal_drafts::DraftCompletion::Success("discarded".into())
        }
    })
    .await;
    assert_eq!(draft.status(), StatusCode::FORBIDDEN);
    assert!(owner.decision(id, Some(true)).unwrap());
    let retry =
        crate::personal_drafts::submit(&req, mobile(), |_, _, _, _| panic!("unexpected retry"))
            .await;
    assert_eq!(retry.status(), StatusCode::CONFLICT);
    assert!(state.revoke_device(id));
    let expired =
        crate::personal_drafts::submit(&req, original, |_, _, _, _| panic!("expired device")).await;
    assert_eq!(expired.status(), StatusCode::UNAUTHORIZED);
    let counts=db.with_conn(|c|Ok(c.query_row(
       "SELECT count(draft),count(input_mac),(SELECT COUNT(*) FROM personal_assist_signals) FROM personal_reply_drafts",[],
       |r|Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?))
    )?)).unwrap();
    assert_eq!(counts, (0, 0, 0));
}

#[tokio::test]
async fn personal_access_disable_during_draft_rejects_every_earlier_grant() {
    use af_desk_db::personal_drafts::DraftCompletion;
    let (db, state, before) = setup();
    let data_dir = std::env::temp_dir().join(format!("af-pa-disable-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let connection = Some(PersonalConnection(Uuid::new_v4()));
    let access = |mut grant: PersonalAssistGrant| {
        grant.connection = connection;
        DraftGrant {
            grant,
            capability: || State::Available,
        }
    };
    let body =
        serde_json::to_vec(&json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"답장"}))
            .unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: LOCAL,
        raw_query: None,
        body: &body,
        csp_host: None,
        skip_csp: true,
    };
    let draft = crate::personal_drafts::submit(&req, access(before.clone()), {
        let db = Arc::clone(&db);
        let state = Arc::clone(&state);
        let data_dir = data_dir.clone();
        move |_, _, _, _| {
            let off = json!({"personalAssist": {"replyStyleEnabled": false}});
            let saved = change_owner_settings(
                &db,
                &state,
                &data_dir,
                &off,
                af_desk_db::SettingsWriter::LocalOwner,
            )
            .unwrap();
            assert_eq!(saved["personalAssist"]["replyStyleEnabled"], false);
            DraftCompletion::Success("discarded".into())
        }
    })
    .await;
    assert_eq!(draft.status(), StatusCode::SERVICE_UNAVAILABLE);
    assert!(
        before
            .confirm::<()>(|| panic!("stale feature generation"))
            .is_err()
    );
    let stale = crate::personal_drafts::submit(&req, access(before.clone()), |_, _, _, _| {
        panic!("stale execution")
    })
    .await;
    assert_eq!(stale.status(), StatusCode::SERVICE_UNAVAILABLE);

    let on = json!({"personalAssist": {"replyStyleEnabled": true}});
    let reenabled = change_owner_settings(
        &db,
        &state,
        &data_dir,
        &on,
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap();
    assert_eq!(reenabled["personalAssist"]["replyStyleEnabled"], true);
    let stale_after_reenable =
        crate::personal_drafts::submit(&req, access(before), |_, _, _, _| {
            panic!("stale execution after reenable")
        })
        .await;
    assert_eq!(stale_after_reenable.status(), StatusCode::FORBIDDEN);

    let after = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    assert!(after.is_current());
    let retry = crate::personal_drafts::submit(&req, access(after), |_, _, _, _| {
        panic!("unexpected retry")
    })
    .await;
    assert_eq!(retry.status(), StatusCode::CONFLICT);
    let counts = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT count(draft), count(input_mac),
                        (SELECT COUNT(*) FROM personal_assist_signals)
                 FROM personal_reply_drafts",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )?)
        })
        .unwrap();
    assert_eq!(counts, (0, 0, 0));
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn personal_access_failed_disable_save_still_retires_earlier_grants() {
    let (db, state, before) = setup();
    assert!(before.is_current());
    let data_dir = std::env::temp_dir().join(format!("af-pa-save-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    std::fs::write(
        data_dir.join("settings.json"),
        r#"{"personalAssist":{"replyStyleEnabled":true}}"#,
    )
    .unwrap();
    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER fail_save BEFORE INSERT ON events
             BEGIN SELECT RAISE(ABORT,'settings save'); END;",
        )?)
    })
    .unwrap();
    let off = json!({"personalAssist": {"replyStyleEnabled": false}});
    let error = change_owner_settings(
        &db,
        &state,
        &data_dir,
        &off,
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap_err();
    assert!(error.to_string().contains("settings save"), "{error}");
    assert!(!before.is_current());
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn personal_access_rejected_settings_changes_keep_grants_until_an_accepted_disable() {
    let (db, state, before) = setup();
    let data_dir = std::env::temp_dir().join(format!("af-pa-reject-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let settings = data_dir.join("settings.json");
    let enabled = r#"{"personalAssist":{"replyStyleEnabled":true}}"#;
    std::fs::write(&settings, enabled).unwrap();
    let off = json!({"personalAssist": {"replyStyleEnabled": false}});
    let on = json!({"personalAssist": {"replyStyleEnabled": true}});
    let rejected = [
        (off.clone(), false, "owner_required"),
        (on.clone(), false, "owner_required"),
        (json!({"personalAssist": null}), false, "owner_required"),
        (
            json!({"personalAssist": {"replyStyleEnabled": false}, "theme": "dark"}),
            true,
            "invalid_settings_patch",
        ),
        (
            json!({"personalAssist": {"replyStyleEnabled": false, "other": true}}),
            true,
            "invalid_settings_patch",
        ),
        (
            json!({"personalAssist": null}),
            true,
            "invalid_settings_patch",
        ),
        (
            json!({"personalAssist": {"replyStyleEnabled": null}}),
            true,
            "invalid_settings_patch",
        ),
    ];
    let assert_all_rejected = |grant: &PersonalAssistGrant, saved: &[u8]| {
        for (patch, is_owner, expected) in &rejected {
            let writer = if *is_owner {
                af_desk_db::SettingsWriter::LocalOwner
            } else {
                af_desk_db::SettingsWriter::Other
            };
            let error = change_owner_settings(&db, &state, &data_dir, patch, writer).unwrap_err();
            let code = match error {
                DbError::Forbidden { code, .. }
                | DbError::Conflict { code, .. }
                | DbError::InvalidInput { code, .. } => code,
                other => panic!("{patch}: {other}"),
            };
            assert_eq!(code, *expected, "{patch}");
            assert!(grant.is_current(), "{patch}");
            assert_eq!(std::fs::read(&settings).unwrap(), saved, "{patch}");
        }
    };
    assert_all_rejected(&before, enabled.as_bytes());
    let idempotent_on = change_owner_settings(
        &db,
        &state,
        &data_dir,
        &on,
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap();
    assert_eq!(idempotent_on["personalAssist"]["replyStyleEnabled"], true);
    assert!(before.is_current());

    let unreleased = Batch2State::default();
    assert!(matches!(
        change_owner_settings(
            &db,
            &unreleased,
            &data_dir,
            &on,
            af_desk_db::SettingsWriter::LocalOwner,
        ),
        Err(DbError::Conflict {
            code: "reply_style_unavailable",
            ..
        })
    ));

    change_owner_settings(
        &db,
        &state,
        &data_dir,
        &off,
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap();
    assert!(!before.is_current());
    assert!(capture(&db, &state, &IngressMode::Local, LOCAL, None).is_err());
    let reenabled = change_owner_settings(
        &db,
        &state,
        &data_dir,
        &on,
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap();
    assert_eq!(reenabled["personalAssist"]["replyStyleEnabled"], true);
    let after = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    let saved_after_reenable = std::fs::read(&settings).unwrap();
    assert_all_rejected(&after, &saved_after_reenable);
    assert!(
        before
            .confirm::<()>(|| panic!("stale feature generation"))
            .is_err()
    );
    std::fs::remove_dir_all(data_dir).unwrap();
}

#[test]
fn change_owner_settings_enforces_local_vs_owner_approval_tiers() {
    let (db, state, _) = setup();
    let data_dir = std::env::temp_dir().join(format!("af-pa-optin-tier-{}", Uuid::new_v4()));
    std::fs::create_dir_all(&data_dir).unwrap();
    let settings = data_dir.join("settings.json");

    change_owner_settings(
        &db,
        &state,
        &data_dir,
        &json!({
            "lsp": { "enabled": true, "bridgeEnabled": true, "directDownload": true },
            "bots": { "memoryRestoreReview": true }
        }),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .unwrap();
    let snapshot = std::fs::read(&settings).unwrap();

    for blocked in [
        json!({ "lsp": { "enabled": false } }),
        json!({ "lsp": { "directDownload": false } }),
        json!({ "bots": { "memoryRestoreReview": false } }),
        json!({ "lsp": null }),
        json!({ "bots": null }),
    ] {
        let err = change_owner_settings(
            &db,
            &state,
            &data_dir,
            &blocked,
            af_desk_db::SettingsWriter::OwnerApproval,
        )
        .unwrap_err();
        assert!(
            matches!(
                err,
                DbError::Forbidden {
                    code: "owner_required",
                    ..
                }
            ),
            "{blocked}: {err:?}"
        );
    }
    assert_eq!(std::fs::read(&settings).unwrap(), snapshot);

    let updated = change_owner_settings(
        &db,
        &state,
        &data_dir,
        &json!({
            "sessions": { "conversationQuote": true, "approvedRecall": true },
            "providers": {
                "multiAccountLogin": true,
                "agyReadOnlySandbox": true,
                "claudeForceLivePreflight": true
            }
        }),
        af_desk_db::SettingsWriter::OwnerApproval,
    )
    .unwrap();
    assert_eq!(updated["lsp"]["directDownload"], true);
    assert_eq!(updated["bots"]["memoryRestoreReview"], true);
    assert_eq!(updated["sessions"]["conversationQuote"], true);
    assert_eq!(updated["sessions"]["approvedRecall"], true);
    assert_eq!(updated["providers"]["multiAccountLogin"], true);
    assert_eq!(updated["providers"]["agyReadOnlySandbox"], true);
    assert_eq!(updated["providers"]["claudeForceLivePreflight"], true);
    std::fs::remove_dir_all(data_dir).unwrap();
}

async fn personal_assist_http(
    listener: tokio::net::TcpListener,
    db: Arc<DeskDb>,
    mut grant: PersonalAssistGrant,
    capability: State,
    actor: &'static str,
    style_outputs: Arc<Mutex<VecDeque<&'static str>>>,
) {
    use http_body_util::BodyExt;
    use hyper_util::rt::TokioIo;
    let (stream, _) = listener.accept().await.unwrap();
    grant.connection = Some(PersonalConnection(Uuid::new_v4()));
    let service = hyper::service::service_fn(move |wire: hyper::Request<hyper::body::Incoming>| {
        let db = Arc::clone(&db);
        let grant = grant.clone();
        let style_outputs = Arc::clone(&style_outputs);
        async move {
            let (parts, body) = wire.into_parts();
            let path = parts.uri.path().strip_prefix("/api").unwrap();
            let mut req = PersonalAssistRequest {
                db: &db,
                actor,
                body: &[],
                raw_query: parts.uri.query(),
                csp_host: None,
                skip_csp: true,
            };
            if let Some(mut rejection) =
                crate::routes_personal_assist::before_body(&parts.method, path, &req, capability)
            {
                rejection
                    .headers_mut()
                    .insert(http::header::CONNECTION, HeaderValue::from_static("close"));
                return Ok::<_, std::convert::Infallible>(rejection);
            }
            let value = body.collect().await.unwrap().to_bytes();
            req.body = &value;
            let response = if path == "/personal-assist/drafts" {
                let access = DraftGrant {
                    grant,
                    capability: || State::Available,
                };
                crate::personal_drafts::submit(&req, access, |_, _, input, _| {
                    let draft = input.strip_prefix("초안 요청 ").unwrap_or("답장");
                    af_desk_db::personal_drafts::DraftCompletion::Success(draft.into())
                })
                .await
            } else if let Some(id) = crate::personal_drafts::style::id(path) {
                let access = DraftGrant {
                    grant,
                    capability: || State::Available,
                };
                crate::personal_drafts::style::submit(&req, access, id, move |_, _, _, _| {
                    let output = style_outputs
                        .lock()
                        .unwrap()
                        .pop_front()
                        .expect("unexpected style execution");
                    af_desk_db::personal_drafts::DraftCompletion::Success(output.into())
                })
                .await
            } else {
                handle_with_state(&parts.method, path, &req, capability, Some(Ok(grant)))
                    .await
                    .unwrap()
            };
            Ok(response)
        }
    });
    hyper::server::conn::http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .await
        .unwrap();
}

#[tokio::test]
async fn personal_access_http_signal_rejected_before_body_without_writes() {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    pub use tokio::time::{Duration, timeout};
    let (db, b2, owner) = setup();
    let phone = pair(&b2, "mobile:standard");
    assert!(owner.decision(&phone.session_id, Some(true)).unwrap());
    let mobile = capture(
        &db,
        &b2,
        &IngressMode::Local,
        "mobile:standard",
        Some(&phone.session_token),
    )
    .unwrap();
    let changes = || db.with_conn(|conn| Ok(conn.total_changes())).unwrap();
    let start = changes();
    for (state, grant, actor, expected) in [
        (
            State::Unavailable(crate::capability::Reason::Disabled),
            owner.clone(),
            LOCAL,
            503,
        ),
        (State::Available, mobile, "mobile:standard", 403),
        (State::Available, owner, LOCAL, 405),
    ] {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let service = tokio::spawn(personal_assist_http(
            listener,
            db.clone(),
            grant,
            state,
            actor,
            Default::default(),
        ));
        let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
        let request = format!(
            "POST /api/personal-assist/signals HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/json\r\nContent-Length: 2048\r\nExpect: 100-continue\r\n\r\n"
        );
        stream.write_all(request.as_bytes()).await.unwrap();
        let mut stream = BufReader::new(stream);
        let mut headers = String::new();
        timeout(Duration::from_secs(3), async {
            loop {
                let n = stream.read_line(&mut headers).await.unwrap();
                assert_ne!(n, 0);
                if headers.ends_with("\r\n\r\n") {
                    break;
                }
            }
        })
        .await
        .expect("read request body before rejecting");
        assert!(
            headers.starts_with(&format!("HTTP/1.1 {expected} ")),
            "{headers}"
        );
        let headers = headers.to_ascii_lowercase();
        assert!(headers.contains("cache-control: no-store"));
        let allow = headers
            .lines()
            .find_map(|h| h.strip_prefix("allow:"))
            .map(str::trim);
        assert_eq!(allow, (expected == 405).then_some(""));
        drop(stream);
        service.await.unwrap();
        assert_eq!(changes(), start);
    }
}

#[tokio::test]
async fn personal_access_http_drafts_only_new_successes_advance_the_suggestion() {
    use http_body_util::BodyExt;
    use hyper_util::rt::TokioIo;
    use serde_json::Value;
    async fn post(
        sender: &mut hyper::client::conn::http1::SendRequest<Full<Bytes>>,
        path: &str,
        body: Value,
    ) -> Value {
        let req = hyper::Request::post(format!("/api/personal-assist/{path}"))
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(&body).unwrap())))
            .unwrap();
        let response = sender.send_request(req).await.unwrap();
        assert_eq!(response.status(), StatusCode::OK);
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }
    let (db, _b2, owner) = setup();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let identity = owner.context.clone();
    let service = tokio::spawn(personal_assist_http(
        listener,
        db.clone(),
        owner,
        State::Available,
        LOCAL,
        Default::default(),
    ));
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    let connection = tokio::spawn(conn);
    for expected in ["none", "none", "show"] {
        let request = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"hello"});
        let result = post(&mut sender, "drafts", request.clone()).await;
        assert_eq!(post(&mut sender, "drafts", request).await, result);
        let evaluation=post(&mut sender,"suggestions/evaluate",json!({
           "accountId":identity.account_id, "deviceId":identity.device_id,"requestId":result["requestId"]
        })).await;
        assert_eq!(evaluation["decision"], expected);
    }
    drop(sender);
    connection.await.unwrap().unwrap();
    service.await.unwrap();
    let counts = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*),(SELECT COUNT(*) FROM personal_assist_server_receipts),
        (SELECT COUNT(*) FROM personal_assist_exposures) FROM personal_assist_signals",
                [],
                |r| {
                    Ok((
                        r.get::<_, i64>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, i64>(2)?,
                    ))
                },
            )?)
        })
        .unwrap();
    assert_eq!(counts, (3, 3, 1));
}

#[tokio::test]
async fn personal_access_http_apply_style_requires_saved_examples_and_honors_revoke() {
    use http_body_util::BodyExt;
    use hyper_util::rt::TokioIo;
    use serde_json::Value;
    async fn post(
        sender: &mut hyper::client::conn::http1::SendRequest<Full<Bytes>>,
        path: &str,
        body: Value,
        status: u16,
    ) -> Value {
        let req = hyper::Request::post(format!("/api/personal-assist/{path}"))
            .header("host", "127.0.0.1")
            .header("content-type", "application/json")
            .body(Full::new(Bytes::from(serde_json::to_vec(&body).unwrap())))
            .unwrap();
        let response = sender.send_request(req).await.unwrap();
        assert_eq!(response.status().as_u16(), status);
        if path.contains("/apply-style") {
            assert_eq!(response.headers()[http::header::CACHE_CONTROL], "no-store");
        }
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        serde_json::from_slice(&bytes).unwrap()
    }
    let (db, _b2, owner) = setup();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let account = owner.context.account_id.clone();
    let changed = [
        ("목요일 오후 2시에 뵙겠습니다", "금요일 오후 2시에 뵐게요!"),
        ("목요일 오후 2시에 뵙겠습니다", "목요일 오후 3시에 뵐게요!"),
        ("김진님 감사합니다", "홍진님 고맙습니다"),
        ("100원 감사합니다", "200원 고맙습니다"),
    ];
    let styled = "좋아요, 목요일 오후 2시에 뵐게요!";
    let outputs = Arc::new(Mutex::new(
        std::iter::once(styled)
            .chain(changed.iter().map(|(_, candidate)| *candidate))
            .collect::<VecDeque<_>>(),
    ));
    let service = tokio::spawn(personal_assist_http(
        listener,
        db.clone(),
        owner,
        State::Available,
        LOCAL,
        outputs.clone(),
    ));
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    let connection = tokio::spawn(conn);
    let request = json!({
        "clientRequestId": Uuid::new_v4().to_string(),
        "input": "초안 요청 목요일 오후 2시에 뵙겠습니다"
    });
    let draft = post(&mut sender, "drafts", request.clone(), 200).await;
    assert_eq!(draft["draft"], "목요일 오후 2시에 뵙겠습니다");
    let id = draft["requestId"].as_str().unwrap();
    let path = format!("drafts/{id}/apply-style");
    assert_eq!(
        post(&mut sender, &path, json!({}), 409).await["error"]["code"],
        "style_unavailable"
    );
    post(
        &mut sender,
        "style/examples",
        json!({"accountId":account,"text":"알겠습니다"}),
        201,
    )
    .await;
    assert_eq!(
        post(&mut sender, &path, json!({"accountId":account}), 400).await["error"]["code"],
        "invalid_request"
    );
    assert_eq!(outputs.lock().unwrap().len(), changed.len() + 1);
    let expected = json!({"requestId":id,"styledDraft":styled});
    for _ in 0..2 {
        assert_eq!(post(&mut sender, &path, json!({}), 200).await, expected);
    }
    assert_eq!(outputs.lock().unwrap().len(), changed.len());
    assert_eq!(
        post(&mut sender, "drafts", request.clone(), 200).await,
        draft
    );
    for (original, candidate) in changed {
        let source = json!({
            "clientRequestId": Uuid::new_v4().to_string(),
            "input": format!("초안 요청 {original}")
        });
        let saved = post(&mut sender, "drafts", source.clone(), 200).await;
        assert_eq!(saved["draft"], original);
        let draft_id = saved["requestId"].as_str().unwrap();
        let apply = format!("drafts/{draft_id}/apply-style");
        for _ in 0..2 {
            let rejected = post(&mut sender, &apply, json!({}), 422).await;
            assert_eq!(rejected["error"]["code"], "style_facts_unverified");
            assert!(!rejected.to_string().contains(candidate));
        }
        let restored = post(&mut sender, "drafts", source, 200).await;
        assert_eq!(restored["requestId"], draft_id);
        assert_eq!(
            restored["draft"].as_str().unwrap().as_bytes(),
            original.as_bytes()
        );
    }
    assert!(outputs.lock().unwrap().is_empty());
    let counts: (i64, i64, i64, i64) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT count(*), count(styled),
                 (SELECT count(*) FROM personal_assist_signals),
                 (SELECT count(*) FROM personal_assist_server_receipts)
                 FROM personal_styled_drafts",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
            )?)
        })
        .unwrap();
    let requested = i64::try_from(changed.len() + 1).unwrap();
    assert_eq!(counts, (requested, 1, requested, requested));
    post(
        &mut sender,
        "style/revoke",
        json!({"accountId":account}),
        200,
    )
    .await;
    assert_eq!(
        post(&mut sender, &path, json!({}), 409).await["error"]["code"],
        "style_changed"
    );
    assert_eq!(post(&mut sender, "drafts", request, 200).await, draft);
    drop(sender);
    connection.await.unwrap().unwrap();
    service.await.unwrap();
}
