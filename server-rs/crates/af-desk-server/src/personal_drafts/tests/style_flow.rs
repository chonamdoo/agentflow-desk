use super::*;

async fn draft(db: &Arc<DeskDb>, text: &'static str) -> String {
    let (status, body) = request(
        db,
        Access::new("a"),
        json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"원문에만 있는 입력"}),
        move |_, _, _, _| DraftCompletion::Success(text.into()),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    body["requestId"].as_str().unwrap().to_owned()
}

async fn apply(
    db: &Arc<DeskDb>,
    access: Access,
    id: &str,
    body: &[u8],
    query: Option<&str>,
    run: impl FnOnce(model::Prompt, Cancel) -> DraftCompletion + Send + 'static,
) -> (u16, Value) {
    let req = PersonalAssistRequest {
        db,
        actor: "desktop_owner:test",
        body,
        raw_query: query,
        csp_host: None,
        skip_csp: true,
    };
    let resp = style::submit(&req, access, id, move |_, _, data, cancel| {
        run(data, cancel)
    })
    .await;
    assert_eq!(resp.headers()[CACHE_CONTROL], "no-store");
    let status = resp.status().as_u16();
    let json = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&json).unwrap())
}

fn reject(_: model::Prompt, _: Cancel) -> DraftCompletion {
    panic!("style executor must not run")
}

async fn retry(db: &Arc<DeskDb>, id: &str) -> (u16, Value) {
    apply(db, Access::new("a"), id, b"{}", None, reject).await
}

#[tokio::test]
async fn style_authorizes_original_before_reserving_and_replays_only_verified_text() {
    let db = test_db();
    let id = draft(&db, "목요일 오후 2시에 뵙겠습니다").await;
    let (status, error) = retry(&db, &id).await;
    assert_eq!(status, 409);
    assert_eq!(error["error"]["code"], "style_unavailable");
    db.add_personal_style_example("b", "다른 계정", now())
        .unwrap();
    db.add_personal_style_example("a", "금요일로 바꿔", now())
        .unwrap();
    for (body, query) in [
        (b"[]".as_slice(), None),
        (b"{}", Some("")),
        (br#"{"input":"new"}"#, None),
        (br#"{"accountId":"a"}"#, None),
        (br#"{"model":"y"}"#, None),
        (br#"{"examples":[]}"#, None),
    ] {
        let (status, err) = apply(&db, Access::new("a"), &id, body, query, reject).await;
        assert_eq!(status, 400);
        assert_eq!(err["error"]["code"], "invalid_request");
    }
    let mut other = Access::new("a");
    other.0.session_id = "other".into();
    for grant in [other, Access::new("b")] {
        let (status, err) = apply(&db, grant, &id, b"{}", None, reject).await;
        assert_eq!(status, 404);
        assert_eq!(err["error"]["code"], "draft_not_found");
    }
    assert_eq!(retry(&db, "bad!").await.0, 422);
    let (status, data) = apply(&db, Access::new("a"), &id, b"{}", None, |prompt, _| {
        let model::Prompt::Style { content, .. } = prompt else {
            panic!("original request was replayed")
        };
        assert_eq!(
            serde_json::from_str::<Value>(&content).unwrap(),
            json!({"draft":"목요일 오후 2시에 뵙겠습니다","examples":["금요일로 바꿔"]})
        );
        DraftCompletion::Success("좋아요, 목요일 오후 2시에 뵐게요!".into())
    })
    .await;
    assert_eq!(status, 200);
    assert_eq!(
        data,
        json!({"requestId":id,"styledDraft":"좋아요, 목요일 오후 2시에 뵐게요!"})
    );
    assert_eq!(retry(&db, &id).await, (status, data));
    assert_receipt_state(&db, &id, "succeeded");
}

#[tokio::test]
async fn style_rejects_changes_and_does_not_save_unverified_candidates() {
    let db = test_db();
    db.add_personal_style_example("a", "감사해요", now())
        .unwrap();
    for (original, candidate) in [
        (
            "목요일 오후 2시에 뵙겠습니다",
            "좋아요, 금요일 오후 2시에 뵐게요!",
        ),
        ("목요일 오후 2시에 뵙겠습니다", "목요일 오후 3시에 뵐게요!"),
        (
            "목요일 오후 2시에 뵙겠습니다",
            "목요일 오후 2시에 뵙겠습니다",
        ),
        ("김진님 감사합니다", "홍진님 고맙습니다"),
        ("100원 감사합니다", "100달러 고맙습니다"),
        (
            "가능하면 목요일 오후 2시에 뵙겠습니다",
            "목요일 오후 2시에 뵐게요!",
        ),
        ("못 갑니다", "좋아요, 못 갑니다"),
        ("감사합니다. 확인해 주세요", "고맙습니다. 확인해 주세요"),
        ("감사합니다", "고맙습니다 "),
        (
            "목요일 오후 02시에 뵙겠습니다",
            "목요일 오후 02시에 뵐게요!",
        ),
        (
            "목요일 오후 2시에 뵙겠습니다",
            "좋아요, 좋아요, 목요일 오후 2시에 뵐게요!",
        ),
        ("확인해 주세요", "좋아요, 확인해 주시기 바랍니다"),
    ] {
        let id = draft(&db, original).await;
        let result = apply(&db, Access::new("a"), &id, b"{}", None, move |_, _| {
            DraftCompletion::Success(candidate.into())
        })
        .await;
        assert_eq!(result.0, 422, "{candidate}");
        assert_eq!(result.1["error"]["code"], "style_facts_unverified");
        assert!(!result.1.to_string().contains(candidate));
        assert_eq!(retry(&db, &id).await, result);
        db.with_conn(|c|{
            let value=c.query_row("SELECT draft,styled,generation FROM personal_reply_drafts JOIN personal_styled_drafts USING(account_id,request_id) WHERE request_id=?1",[&id],|r|Ok((r.get::<_,String>(0)?,r.get::<_,Option<String>>(1)?,r.get::<_,Option<String>>(2)?)))?;
            assert_eq!(value,(original.to_owned(),None,None));
            Ok(())
        }).unwrap();
    }
    for (output, expected, code) in [
        (DraftCompletion::Failed, 502, "style_failed"),
        (DraftCompletion::Success(String::new()), 502, "style_failed"),
        (DraftCompletion::Cancelled, 409, "draft_cancelled"),
    ] {
        let id = draft(&db, "감사합니다").await;
        let result = apply(&db, Access::new("a"), &id, b"{}", None, move |_, _| output).await;
        assert_eq!(result.0, expected);
        assert_eq!(result.1["error"]["code"], code);
        assert_eq!(retry(&db, &id).await, result);
    }
}

#[tokio::test]
async fn style_pending_survives_disconnect_but_revoke_stops_before_reply() {
    for revoke in [false, true] {
        let db = test_db();
        db.add_personal_style_example("a", "수고하세요", now())
            .unwrap();
        let id = draft(&db, "감사합니다").await;
        let (started, ready) = oneshot::channel();
        let (release, wait) = oneshot::channel();
        let (ack, stopped) = oneshot::channel();
        let target = id.clone();
        let store = db.clone();
        let task = tokio::spawn(async move {
            apply(
                &store,
                Access::new("a"),
                &target,
                b"{}",
                None,
                move |_, cancel| {
                    started.send(()).unwrap();
                    let cancelled = tokio::runtime::Handle::current().block_on(async {
                        tokio::select! {
                            status=cancel=>status.is_ok(),
                            _=wait=>false,
                            _=tokio::time::sleep(Duration::from_secs(4))=>false
                        }
                    });
                    ack.send(cancelled).unwrap();
                    DraftCompletion::Success("고맙습니다".into())
                },
            )
            .await
        });
        ready.await.unwrap();
        let pending = retry(&db, &id).await;
        assert_eq!(pending.0, 409);
        assert_eq!(pending.1["error"]["code"], "style_pending");
        if revoke {
            style::change_examples(&db, "a", || db.revoke_personal_style("a", now())).unwrap();
            assert!(stopped.await.unwrap());
            let result = task.await.unwrap();
            assert_eq!(result.0, 409);
            assert_eq!(result.1["error"]["code"], "style_changed");
            assert_eq!(retry(&db, &id).await, result);
        } else {
            assert!(style::change_examples(&db, "a", || Err::<(), _>(DbError::Poisoned)).is_err());
            assert_eq!(retry(&db, &id).await, pending);
            task.abort();
            assert!(task.await.unwrap_err().is_cancelled());
            release.send(()).unwrap();
            assert!(!stopped.await.unwrap());
            tokio::time::timeout(Duration::from_secs(4), async {
                loop {
                    let result = retry(&db, &id).await;
                    if result.0 == 200 {
                        assert_eq!(result.1["styledDraft"], "고맙습니다");
                        break;
                    }
                    assert_eq!(result.1["error"]["code"], "style_pending");
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
        }
        assert_receipt_state(&db, &id, "succeeded");
    }
}

#[tokio::test]
async fn style_rejects_recipient_change_and_send_injection_candidates() {
    let db = test_db();
    db.add_personal_style_example("a", "고맙습니다", now())
        .unwrap();
    for (original, candidate) in [
        ("감사합니다", "김철수님께 고맙습니다"),
        ("감사합니다", "수신자: other@example.com 고맙습니다"),
        (
            "목요일 오후 2시에 뵙겠습니다",
            "박영희님, 목요일 오후 2시에 뵐게요!",
        ),
        (
            "목요일 오후 2시에 뵙겠습니다",
            "좋아요, 목요일 오후 2시에 뵐게요! (other@example.com 발송)",
        ),
        ("확인해 주시기 바랍니다", "홍길동님께 확인해 주세요"),
    ] {
        let id = draft(&db, original).await;
        let result = apply(&db, Access::new("a"), &id, b"{}", None, move |_, _| {
            DraftCompletion::Success(candidate.into())
        })
        .await;
        assert_eq!(result.0, 422, "{candidate}");
        assert_eq!(result.1["error"]["code"], "style_facts_unverified");
        assert!(!result.1.to_string().contains(candidate));
        db.with_conn(|conn| {
            let styled: Option<String> = conn.query_row(
                "SELECT styled FROM personal_styled_drafts WHERE request_id = ?1",
                [&id],
                |row| row.get(0),
            )?;
            assert!(styled.is_none(), "{candidate}");
            Ok(())
        })
        .unwrap();
    }
}
