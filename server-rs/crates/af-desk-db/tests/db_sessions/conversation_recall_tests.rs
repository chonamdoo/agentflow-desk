use af_desk_db::conversation_recall::*;
use af_desk_db::migrate::DeskDb;
use af_desk_db::test_support::migrations_dir;
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db_core::DbError;
use rusqlite::params;
use serde_json::Value;
use serde_json::json;

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db")
}

fn seed_project_and_session(db: &DeskDb, slug: &str) -> (String, String) {
    let (proj, _) = db
        .create_project(&json!({
            "name": format!("Proj {slug}"),
            "slug": slug,
            "path": format!("/tmp/recall-unit-{slug}")
        }))
        .expect("create project");
    let (sess, _) = db
        .create_session(
            &json!({
                "projectId": proj.id,
                "role": "agent",
                "provider": "claude",
                "cwd": format!("/tmp/recall-unit-{slug}")
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("create session");
    (proj.id, sess.id)
}

#[test]
fn search_and_source_work_beyond_200_items_and_reject_assistant_echo() {
    let db = open_db();
    let (proj_id, sid) = seed_project_and_session(&db, "alpha");

    let first = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "Synthetic owner directive alpha-0001: keep checklist verbatim." }),
            TurnOrigin::Owner,
        )
        .expect("first owner item");
    let first_item_id = first["itemId"].as_str().expect("itemId").to_string();

    for idx in 0..210 {
        let text = format!("Filler owner turn {idx:03} without target keyword");
        db.append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": text }),
            TurnOrigin::Owner,
        )
        .expect("filler");
    }

    let assistant_id = "item-assistant-echo";
    db.with_conn(|conn| {
        let data = json!({
            "id": assistant_id,
            "kind": "assistant_message",
            "text": "Assistant echoing: Synthetic owner directive alpha-0001: keep checklist verbatim."
        })
        .to_string();
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, ?2, ?1, 't-asst', 999, 'assistant_message', 'completed', ?3, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            params![sid, assistant_id, data],
        )?;
        Ok(())
    })
    .expect("insert assistant echo");

    let host_turn = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({ "text": "Synthetic owner directive alpha-0001 from host origin" }),
            TurnOrigin::Host,
        )
        .expect("host turn");
    let host_item_id = host_turn["itemId"]
        .as_str()
        .expect("host itemId")
        .to_string();

    let search = db
        .search_owner_transcripts(
            "alpha-0001",
            OwnerTranscriptSearchScope {
                project_id: Some(&proj_id),
                session_id: None,
                role: Some("agent"),
                exclude_archived: false,
            },
            20,
            None,
        )
        .expect("search");
    assert_eq!(search.hits.len(), 1);
    assert_eq!(search.hits[0].item_id, first_item_id);
    assert_eq!(search.hits[0].speaker_origin, "owner");
    assert_eq!(search.hits[0].project_id.as_deref(), Some(proj_id.as_str()));
    assert_eq!(search.hits[0].visibility_scope, "private_session");

    let source = db
        .get_owner_item_source(&sid, &first_item_id)
        .expect("source beyond 200 items");
    assert_eq!(
        source.text,
        "Synthetic owner directive alpha-0001: keep checklist verbatim."
    );
    assert_eq!(source.content_revision, 1);
    assert_eq!(source.content_sha256, compute_content_sha256(&source.text));

    let err_asst = db
        .get_owner_item_source(&sid, assistant_id)
        .expect_err("assistant item denied");
    assert!(matches!(
        err_asst,
        DbError::Forbidden {
            code: ERR_RECALL_PERMISSION_DENIED,
            ..
        }
    ));

    let err_host = db
        .get_owner_item_source(&sid, &host_item_id)
        .expect_err("host item denied");
    assert!(matches!(
        err_host,
        DbError::Forbidden {
            code: ERR_RECALL_PERMISSION_DENIED,
            ..
        }
    ));
}

#[test]
fn resolve_enforces_revision_hash_scope_budget_and_non_truncation() {
    let db = open_db();
    let (proj_a, sess_a1) = seed_project_and_session(&db, "scope-a");
    let (sess_a2, _) = db
        .create_session(
            &json!({
                "projectId": proj_a,
                "role": "agent",
                "provider": "claude",
                "cwd": "/tmp/recall-unit-scope-a"
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("sess a2");
    let (_proj_b, sess_b1) = seed_project_and_session(&db, "scope-b");

    let created = db
        .append_session_turn_message(
            &sess_a1,
            "messages",
            &json!({ "text": "Exact synthetic instruction for scope A." }),
            TurnOrigin::Owner,
        )
        .expect("owner item");
    let item_id = created["itemId"].as_str().expect("itemId").to_string();
    let source = db
        .get_owner_item_source(&sess_a1, &item_id)
        .expect("source");
    let good_ref = QuoteRef {
        session_id: sess_a1.clone(),
        item_id: item_id.clone(),
        content_revision: source.content_revision,
        content_sha256: source.content_sha256.clone(),
    };

    let resolved = db
        .resolve_one_shot_quotes_for_session(&sess_a2.id, std::slice::from_ref(&good_ref))
        .expect("same project allowed");
    assert_eq!(resolved.len(), 1);
    assert_eq!(resolved[0].source.text, source.text);
    assert!(!resolved[0].applied.promoted_to_memory);

    let cross_project = db
        .resolve_one_shot_quotes_for_session(&sess_b1, std::slice::from_ref(&good_ref))
        .expect_err("cross project denied");
    assert!(matches!(
        cross_project,
        DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            ..
        }
    ));

    let mut bad_rev = good_ref.clone();
    bad_rev.content_revision = 2;
    let rev_err = db
        .resolve_one_shot_quotes_for_session(&sess_a2.id, &[bad_rev])
        .expect_err("bad rev");
    assert!(matches!(
        rev_err,
        DbError::Conflict {
            code: ERR_SOURCE_REVISION_MISMATCH,
            ..
        }
    ));

    let mut bad_sha = good_ref.clone();
    bad_sha.content_sha256 = "0".repeat(64);
    let sha_err = db
        .resolve_one_shot_quotes_for_session(&sess_a2.id, &[bad_sha])
        .expect_err("bad sha");
    assert!(matches!(
        sha_err,
        DbError::Conflict {
            code: ERR_SOURCE_REVISION_MISMATCH,
            ..
        }
    ));

    let huge_text = "x".repeat(MAX_ONE_SHOT_QUOTE_BYTES + 1);
    let huge = db
        .append_session_turn_message(
            &sess_a1,
            "messages",
            &json!({ "text": huge_text }),
            TurnOrigin::Owner,
        )
        .expect("huge item");
    let huge_id = huge["itemId"].as_str().expect("huge id");
    let huge_src = db
        .get_owner_item_source(&sess_a1, huge_id)
        .expect("huge src");
    let budget_err = db
        .resolve_one_shot_quotes_for_session(
            &sess_a2.id,
            &[QuoteRef {
                session_id: sess_a1,
                item_id: huge_id.to_string(),
                content_revision: huge_src.content_revision,
                content_sha256: huge_src.content_sha256,
            }],
        )
        .expect_err("budget exceeded");
    assert!(matches!(
        budget_err,
        DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            ..
        }
    ));
}

#[test]
fn parse_stored_quote_refs_and_callers_fail_closed_on_corrupted_or_oversized_rows() {
    let db = open_db();
    let (_proj, sid) = seed_project_and_session(&db, "corrupt");

    let corrupted = json!({
        "id": "i-corrupt",
        "kind": "user_message",
        "input": { "text": "hello", "origin": "owner" },
        "quoteRefs": "not-an-array"
    });
    assert!(parse_stored_quote_refs(&corrupted).is_err());
    assert!(check_client_message_idempotency(&corrupted.to_string(), "hello", &json!({})).is_err());

    let oversized_refs: Vec<Value> = (0..=MAX_ONE_SHOT_QUOTE_REFS)
        .map(|i| {
            json!({
                "sessionId": sid,
                "itemId": format!("item-{i}"),
                "contentRevision": 1,
                "contentSha256": "a".repeat(64)
            })
        })
        .collect();
    let oversized = json!({
        "id": "i-oversized",
        "kind": "user_message",
        "input": { "text": "hello", "origin": "owner" },
        "quoteRefs": oversized_refs
    });
    assert!(matches!(
        parse_stored_quote_refs(&oversized),
        Err(DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            ..
        })
    ));
    assert!(matches!(
        check_client_message_idempotency(&oversized.to_string(), "hello", &json!({})),
        Err(DbError::InvalidInput {
            code: ERR_RECALL_BUDGET_EXCEEDED,
            ..
        })
    ));

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             VALUES (?1, 'i-corrupt', ?1, 'turn-corrupt', 1, 'user_message', 'completed', ?2, '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            params![sid, corrupted.to_string()],
        )?;
        Ok(())
    })
    .expect("insert corrupted item");

    assert!(db.load_turn_quote_refs(&sid, "turn-corrupt").is_err());
}

#[test]
fn projectless_sessions_allow_same_session_but_deny_cross_session_quotes() {
    let db = open_db();
    let (sess_1, _) = db
        .create_session(
            &json!({
                "role": "orchestrator",
                "provider": "claude",
                "cwd": "/tmp/recall-unit-projless-1"
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("projless 1");
    let (sess_2, _) = db
        .create_session(
            &json!({
                "role": "agent",
                "sessionMode": "general",
                "provider": "claude",
                "cwd": "/tmp/recall-unit-projless-2"
            }),
            af_desk_db::write_usage::UsageInitiatorKind::Unknown,
        )
        .expect("projless 2");

    let created = db
        .append_session_turn_message(
            &sess_1.id,
            "messages",
            &json!({ "text": "Private projectless instruction." }),
            TurnOrigin::Owner,
        )
        .expect("owner msg");
    let item_id = created["itemId"].as_str().expect("itemId").to_string();
    let src = db.get_owner_item_source(&sess_1.id, &item_id).expect("src");
    let qref = QuoteRef {
        session_id: sess_1.id.clone(),
        item_id,
        content_revision: src.content_revision,
        content_sha256: src.content_sha256,
    };

    let same = db
        .resolve_one_shot_quotes_for_session(&sess_1.id, std::slice::from_ref(&qref))
        .expect("same projectless session allowed");
    assert_eq!(same.len(), 1);

    let cross = db
        .resolve_one_shot_quotes_for_session(&sess_2.id, std::slice::from_ref(&qref))
        .expect_err("different projectless session forbidden");
    assert!(matches!(
        cross,
        DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            ..
        }
    ));

    let new_projless = db
        .resolve_one_shot_quotes_for_scope(None, None, &[qref])
        .expect_err("new projectless session cannot quote another session");
    assert!(matches!(
        new_projless,
        DbError::Forbidden {
            code: ERR_CROSS_SCOPE_RECALL_FORBIDDEN,
            ..
        }
    ));
}
