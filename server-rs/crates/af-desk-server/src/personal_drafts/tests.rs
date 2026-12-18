use super::*;
use http_body_util::BodyExt;
use serde_json::Value;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone)]
struct Access(DraftScope, Arc<AtomicBool>);

impl Access {
    fn new(account: &str) -> Self {
        Self(
            DraftScope {
                account_id: account.into(),
                session_id: "session".into(),
                grant_generation: "grant".into(),
                account_generation: "owner".into(),
                feature_generation: "feature".into(),
            },
            Arc::new(AtomicBool::new(true)),
        )
    }
}
impl DraftAccess for Access {
    fn scope(&self) -> Result<DraftScope, DbError> {
        if self.1.load(Ordering::Acquire) {
            Ok(self.0.clone())
        } else {
            Err(invalidated())
        }
    }
    fn confirm<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        self.scope()?;
        f()
    }
    fn violated_locked(&self, violation: PersonalViolation) -> DbError {
        panic!("unexpected violation {violation:?}")
    }
}

fn test_db() -> Arc<DeskDb> {
    Arc::new(DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap())
}

async fn request(
    db: &Arc<DeskDb>,
    access: Access,
    body: Value,
    executor: impl FnOnce(Access, DraftJob, String, Cancel) -> DraftCompletion + Send + 'static,
) -> (StatusCode, Value) {
    let raw = serde_json::to_vec(&body).unwrap();
    let req = PersonalAssistRequest {
        db,
        actor: "desktop_owner:test",
        body: &raw,
        raw_query: None,
        csp_host: None,
        skip_csp: true,
    };
    let resp = submit(&req, access, executor).await;
    assert_eq!(resp.headers()[CACHE_CONTROL], "no-store");
    let status = resp.status();
    let json = resp.into_body().collect().await.unwrap().to_bytes();
    (status, serde_json::from_slice(&json).unwrap())
}

fn no_model(_: Access, _: DraftJob, _: String, _: Cancel) -> DraftCompletion {
    panic!("unexpected model call")
}

pub(crate) async fn success(db: &Arc<DeskDb>, account: &str, label: &str) -> String {
    let client_id = Uuid::new_v5(&Uuid::NAMESPACE_OID, label.as_bytes()).to_string();
    let (status, body) = request(
        db,
        Access::new(account),
        json!({"clientRequestId":client_id,"input":"답장 작성"}),
        |_, _, _, _| DraftCompletion::Success("확인했어요".into()),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    assert_eq!(body["draft"], "확인했어요");
    assert_ne!(body["requestId"], client_id);
    body["requestId"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn rejects_invalid_input_before_reserving() {
    let db = test_db();
    let id = Uuid::new_v4().to_string();
    for body in [
        json!({"clientRequestId":id,"input":"answer","accountId":"other"}),
        json!({"clientRequestId":id,"input":"answer","taskKind":"personal_reply"}),
        json!({"clientRequestId":id,"input":"answer","recipient":"other"}),
        json!({"clientRequestId":"bad","input":"answer"}),
        json!({"clientRequestId":id,"input":"\u{0}bad"}),
        json!({"clientRequestId":id,"input":" "}),
        json!([id, "answer"]),
    ] {
        let (status, _) = request(&db, Access::new("a"), body, no_model).await;
        assert!(status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY);
    }
    db.with_conn(|conn| {
        for table in [
            "personal_reply_drafts",
            "personal_assist_server_receipts",
            "personal_assist_signals",
        ] {
            let count: i64 =
                conn.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get(0))?;
            assert_eq!(count, 0);
        }
        Ok(())
    })
    .unwrap();
}

fn assert_receipt_state(db: &DeskDb, request_id: &str, status: &str) {
    db.with_conn(|c| {
        let preserved: bool = c.query_row(
            "SELECT (SELECT count(*) FROM personal_reply_drafts)=1
                 AND (SELECT count(*) FROM personal_assist_signals)=1
                 AND (SELECT count(*) FROM personal_assist_server_receipts)=1
                 AND EXISTS (SELECT 1 FROM personal_reply_drafts d
                    JOIN personal_assist_signals USING(account_id,request_id)
                    JOIN personal_assist_server_receipts USING(account_id,request_id)
                    WHERE d.request_id=?1 AND d.status=?2
                      AND (d.draft IS NULL)=(?2='expired')
                      AND (d.input_mac IS NULL)=(?2='expired'))",
            [request_id, status],
            |r| r.get(0),
        )?;
        assert!(preserved);
        Ok(())
    })
    .unwrap();
}

#[tokio::test]
async fn different_input_with_same_id_rejects_and_preserves_original_draft() {
    let db = test_db();
    let grant = Access::new("acct-a");
    let id = Uuid::new_v4().to_string();
    let body = json!({"clientRequestId":id,"input":"answer"});
    let (status, original) = request(&db, grant.clone(), body.clone(), |_, _, _, _| {
        DraftCompletion::Success("private".into())
    })
    .await;
    assert_eq!(status, StatusCode::OK);
    let changed = json!({"clientRequestId":id,"input":"different"});
    let (status, reply) = request(&db, grant.clone(), changed, no_model).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reply["error"]["code"], "draft_request_conflict");
    assert!(!reply.to_string().contains("private"));
    assert_receipt_state(&db, original["requestId"].as_str().unwrap(), "succeeded");
    assert_eq!(
        request(&db, grant, body, no_model).await,
        (StatusCode::OK, original)
    );
}

#[tokio::test]
async fn expired_draft_retries_preserve_receipt_without_returning_or_regenerating_text() {
    let db = test_db();
    let grant = Access::new("acct-a");
    let body = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"answer"});
    let (status, original) = request(&db, grant.clone(), body.clone(), |_, _, _, _| {
        DraftCompletion::Success("private".into())
    })
    .await;
    assert_eq!(status, StatusCode::OK);
    let request_id = original["requestId"].as_str().unwrap();
    db.with_conn(|c| {
        assert_eq!(
            c.execute(
                "UPDATE personal_reply_drafts SET closed_at_ms=?1 WHERE request_id=?2",
                (now().saturating_sub(DRAFT_LIFETIME_MS), request_id),
            )?,
            1
        );
        Ok(())
    })
    .unwrap();
    for _ in 0..2 {
        let (status, reply) = request(&db, grant.clone(), body.clone(), no_model).await;
        assert_eq!(status, StatusCode::GONE);
        assert_eq!(reply["error"]["code"], "draft_expired");
        assert!(!reply.to_string().contains("private"));
        assert_receipt_state(&db, request_id, "expired");
    }
}

#[tokio::test]
async fn new_session_cannot_fetch_prior_success() {
    let db = test_db();
    let grant = Access::new("acct-a");
    let id = Uuid::new_v4().to_string();
    let body = json!({"clientRequestId":id,"input":"answer"});
    let (status, first) = request(&db, grant.clone(), body.clone(), |_, _, _, _| {
        DraftCompletion::Success("draft".into())
    })
    .await;
    assert_eq!(status, StatusCode::OK);
    let again = request(&db, grant.clone(), body.clone(), no_model).await;
    assert_eq!(again, (status, first));
    let mut other = grant.clone();
    other.0.session_id = "other".into();
    assert_eq!(
        request(&db, other, body.clone(), no_model).await.0,
        StatusCode::NOT_FOUND
    );
    let mut changed = grant;
    changed.0.account_generation = "renewed".into();
    assert_eq!(
        request(&db, changed, body, no_model).await.0,
        StatusCode::GONE
    );
}

#[tokio::test]
async fn disconnected_client_cannot_trigger_duplicate_while_in_flight() {
    let db = test_db();
    let grant = Access::new("acct-a");
    let body = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"answer"});
    let (ready, started) = oneshot::channel();
    let (release, wait) = oneshot::channel();
    let handle = tokio::spawn({
        let db = db.clone();
        let grant = grant.clone();
        let body = body.clone();
        async move {
            request(&db, grant, body, move |_, _, _, _| {
                ready.send(()).unwrap();
                wait.blocking_recv().unwrap();
                DraftCompletion::Success("ok".into())
            })
            .await
        }
    });
    started.await.unwrap();
    handle.abort();
    let (status, reply) = request(&db, grant.clone(), body.clone(), no_model).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(reply["error"]["code"], "draft_pending");
    release.send(()).unwrap();
    tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let (status, reply) = request(&db, grant.clone(), body.clone(), no_model).await;
            if status == StatusCode::OK {
                assert_eq!(reply["draft"], "ok");
                break;
            }
            assert_eq!(status, StatusCode::CONFLICT);
            tokio::task::yield_now().await;
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn account_switch_during_execution_discards_late_reply() {
    let db = test_db();
    let grant = Access::new("acct-a");
    let body = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"answer"});
    let (status, reply) = request(&db, grant, body.clone(), |access, _, _, _| {
        access.1.store(false, Ordering::Release);
        DraftCompletion::Success("private".into())
    })
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert!(reply.get("draft").is_none());
    let (_, reply) = request(&db, Access::new("acct-a"), body, no_model).await;
    assert_eq!(reply["error"]["code"], "draft_cancelled");
    let rows: i64 = db
        .with_conn(|c| {
            Ok(
                c.query_row("SELECT count(*) FROM personal_assist_signals", [], |r| {
                    r.get(0)
                })?,
            )
        })
        .unwrap();
    assert_eq!(rows, 0);
}

#[derive(Clone)]
struct RevokeAfterCommit(Access, Arc<DeskDb>);

impl DraftAccess for RevokeAfterCommit {
    fn scope(&self) -> Result<DraftScope, DbError> {
        self.0.scope()
    }
    fn confirm<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        let result = self.0.confirm(f)?;
        let committed = self.1.with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts WHERE status='succeeded')",
                [],
                |row| row.get::<_, bool>(0),
            )?)
        })?;
        if committed {
            self.0.1.store(false, Ordering::Release);
        }
        Ok(result)
    }
    fn violated_locked(&self, violation: PersonalViolation) -> DbError {
        self.0.violated_locked(violation)
    }
}

#[tokio::test]
async fn revocation_after_commit_keeps_receipt_but_returns_no_body() {
    let db = test_db();
    let grant = RevokeAfterCommit(Access::new("acct-a"), Arc::clone(&db));
    let body = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"answer"});
    let raw = serde_json::to_vec(&body).unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: "desktop_owner:test",
        body: &raw,
        raw_query: None,
        csp_host: None,
        skip_csp: true,
    };
    let res = submit(&req, grant, |_, _, _, _| {
        DraftCompletion::Success("private".into())
    })
    .await;
    assert_eq!(res.status(), StatusCode::FORBIDDEN);
    let raw = res.into_body().collect().await.unwrap().to_bytes();
    assert!(!String::from_utf8_lossy(&raw).contains("private"));
    let counts = db
        .with_conn(|conn| {
            Ok(conn.query_row(
        "SELECT count(draft),count(input_mac),(SELECT count(*) FROM personal_assist_signals),
        (SELECT count(*) FROM personal_assist_server_receipts) FROM personal_reply_drafts",
        [], |r| Ok((r.get::<_,i64>(0)?,r.get::<_,i64>(1)?,r.get::<_,i64>(2)?,r.get::<_,i64>(3)?))
    )?)
        })
        .unwrap();
    assert_eq!(counts, (0, 0, 1, 1));
    assert_eq!(
        request(&db, Access::new("acct-a"), body, no_model).await.0,
        StatusCode::GONE
    );
}

#[tokio::test]
async fn expiry_retries_after_storage_failure_without_another_request() {
    let db = test_db();
    let request_id = success(&db, "a", "due").await;
    let due = now();
    let before = db
        .with_conn(|conn| {
            conn.execute(
                "UPDATE personal_reply_drafts SET closed_at_ms=?1",
                [due - DRAFT_LIFETIME_MS],
            )?;
            let before: i64 = conn.query_row("SELECT total_changes()", [], |r| r.get(0))?;
            conn.execute_batch(&format!(
                "CREATE TEMP TABLE cleanup_attempt(n INTEGER);
             CREATE TEMP TRIGGER fail_first_cleanup BEFORE UPDATE OF status ON personal_reply_drafts
             WHEN NEW.status='expired' AND total_changes()={before}
             BEGIN
                 INSERT INTO cleanup_attempt VALUES(1);
                 SELECT RAISE(FAIL, 'temporary failure');
             END;"
            ))?;
            Ok(before)
        })
        .unwrap();
    tokio::time::timeout(Duration::from_secs(5), expire_at(Arc::downgrade(&db), due))
        .await
        .unwrap();
    assert_receipt_state(&db, &request_id, "expired");
    let changes: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT total_changes()", [], |row| row.get(0))?))
        .unwrap();
    assert_eq!(changes, before + 2);
}

#[derive(Clone)]
struct LastReadFails(Access, Arc<AtomicBool>, Arc<DeskDb>, bool);

impl DraftAccess for LastReadFails {
    fn scope(&self) -> Result<DraftScope, DbError> {
        self.0.scope()
    }

    fn confirm<T>(&self, f: impl FnOnce() -> Result<T, DbError>) -> Result<T, DbError> {
        if self.1.swap(self.3, Ordering::AcqRel) {
            self.2.with_conn(|conn| {
                conn.execute_batch("SELECT * FROM missing_owner_table")?;
                Ok(())
            })?;
        }
        self.0.confirm(f)
    }

    fn violated_locked(&self, violation: PersonalViolation) -> DbError {
        self.0.violated_locked(violation)
    }
}

#[tokio::test]
async fn late_storage_error_hides_reply_and_preserves_other_drafts() {
    let db = test_db();
    let first = success(&db, "a", "first").await;
    let other = success(&db, "a", "other").await;
    let input = |label: &str| {
        json!({
            "clientRequestId": Uuid::new_v5(&Uuid::NAMESPACE_OID, label.as_bytes()).to_string(),
            "input": "답장 작성"
        })
    };
    let raw = serde_json::to_vec(&input("first")).unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: "desktop_owner:test",
        body: &raw,
        raw_query: None,
        csp_host: None,
        skip_csp: true,
    };
    let grant = LastReadFails(
        Access::new("a"),
        Arc::new(AtomicBool::new(false)),
        db.clone(),
        true,
    );
    let response = submit(&req, grant, |_, _, _, _| panic!("unexpected model call")).await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    let error: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(error["error"]["code"], "draft_store_failed");
    assert!(!error.to_string().contains("확인했어요"));
    for (label, expected) in [("first", first), ("other", other)] {
        let (status, value) = request(&db, Access::new("a"), input(label), no_model).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(value["requestId"], expected);
        assert_eq!(value["draft"], "확인했어요");
    }
}

#[tokio::test]
async fn storage_error_at_commit_cannot_become_a_cancellation_on_retry() {
    let db = test_db();
    let input = json!({"clientRequestId":Uuid::new_v4().to_string(),"input":"answer"});
    let raw = serde_json::to_vec(&input).unwrap();
    let req = PersonalAssistRequest {
        db: &db,
        actor: "desktop_owner:test",
        body: &raw,
        raw_query: None,
        csp_host: None,
        skip_csp: true,
    };
    let grant = LastReadFails(
        Access::new("a"),
        Arc::new(AtomicBool::new(false)),
        db.clone(),
        false,
    );
    let response = submit(&req, grant, |grant, _, _, _| {
        grant.1.store(true, Ordering::Release);
        DraftCompletion::Success("private".to_string())
    })
    .await;
    assert_eq!(response.status(), StatusCode::INTERNAL_SERVER_ERROR);
    for _ in 0..2 {
        let (status, response) = request(&db, Access::new("a"), input.clone(), no_model).await;
        assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(response["error"]["code"], "draft_store_failed");
        assert!(!response.to_string().contains("private"));
    }
    db.with_conn(|c| {
        let no_writes: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM personal_reply_drafts
            WHERE status='store_failed' AND input_mac IS NULL AND draft IS NULL)
            AND NOT EXISTS(SELECT 1 FROM personal_assist_signals)
            AND NOT EXISTS(SELECT 1 FROM personal_assist_server_receipts)",
            [],
            |r| r.get(0),
        )?;
        assert!(no_writes);
        Ok(())
    })
    .unwrap();
}

mod style_flow;
