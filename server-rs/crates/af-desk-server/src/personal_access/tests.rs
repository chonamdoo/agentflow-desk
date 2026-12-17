use super::*;
use crate::routes_batch2::{PairExchangeInput, PairExchangeOutput};
use crate::routes_personal_assist::{PersonalAssistRequest, handle_with_state};

fn setup() -> (Arc<DeskDb>, Arc<Batch2State>, PersonalAssistGrant) {
    let db = Arc::new(
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap(),
    );
    let state = Arc::new(Batch2State::default());
    let grant = capture(&db, &state, &IngressMode::Local, LOCAL, None).unwrap();
    (db, state, grant)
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
    owner.confirm(|| Ok(owner.style_changed_locked())).unwrap();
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
    next.confirm(|| Ok(next.style_changed_locked())).unwrap();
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
