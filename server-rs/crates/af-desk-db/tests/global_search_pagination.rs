#![forbid(unsafe_code)]

use af_desk_db::write_sessions::TurnOrigin;
use std::collections::HashSet;

use af_desk_db::DeskDb;
use serde_json::json;

#[test]
fn write_sessions_populates_item_search_live_and_cursor_paginates_mixed_items() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&mig_dir)).expect("open in-memory db");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p2', 'local', 'Beta', 'beta', '/tmp/beta', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed projects");

    let (s1, _) = db
        .create_session(
            &json!({
                "projectId": "p1",
                "provider": "claude",
                "cwd": "/tmp/alpha"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let (s2, _) = db
        .create_session(
            &json!({
                "projectId": "p2",
                "provider": "claude",
                "cwd": "/tmp/beta"
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");

    let mut expected_s1_ids_newest_first: Vec<String> = Vec::new();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?1, '2026-12-01T00:00:00Z')",
            [&s1.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'legacy-turn', ?1, 'completed', '2026-12-01T00:00:00Z')",
            [&s1.id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, 'legacy-item-1', ?1, 'legacy-turn', 0, 'tool_call', 'completed',
                     '{\"id\":\"legacy-item-1\",\"kind\":\"tool_call\",\"toolKind\":\"command\",\"command\":\"echo G21_NEEDLE legacy\",\"output\":{\"text\":\"ok\"}}',
                     '2026-12-01T00:00:01Z', '2026-12-01T00:00:01Z')",
            [&s1.id],
        )?;
        Ok(())
    })
    .expect("seed legacy unindexed item");
    expected_s1_ids_newest_first.push("legacy-item-1".to_string());

    let t1 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "first user prompt G21_NEEDLE alpha" }),
            TurnOrigin::Host,
        )
        .expect("append user msg 1");
    let u1_id = t1["itemId"].as_str().expect("u1 itemId").to_string();
    expected_s1_ids_newest_first.push(u1_id.clone());

    let live_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search WHERE session_id = ?1 AND item_id = ?2",
                [&s1.id, &u1_id],
                |r| r.get(0),
            )?)
        })
        .expect("query item_search live row");
    assert_eq!(live_count, 1);

    let comp = db
        .complete_session_turn(
            &s1.id,
            t1["threadId"].as_str().expect("threadId"),
            t1["turnId"].as_str().expect("turnId"),
            "assistant reply G21_NEEDLE completed",
            None,
            None,
        )
        .expect("complete turn 1");
    let comp_id = comp["itemId"].as_str().expect("comp itemId").to_string();
    expected_s1_ids_newest_first.push(comp_id.clone());

    let comp_live_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search WHERE session_id = ?1 AND item_id = ?2",
                [&s1.id, &comp_id],
                |r| r.get(0),
            )?)
        })
        .expect("query assistant item_search live row");
    assert_eq!(comp_live_count, 1);

    let t2 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "second prompt G21_NEEDLE queued-target" }),
            TurnOrigin::Host,
        )
        .expect("append user msg 2");
    expected_s1_ids_newest_first.push(t2["itemId"].as_str().expect("u2 itemId").to_string());

    let t3 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "third prompt G21_NEEDLE queued", "whenBusy": "queue" }),
            TurnOrigin::Host,
        )
        .expect("append queued msg 3");
    let u3_id = t3["itemId"].as_str().expect("u3 itemId").to_string();
    expected_s1_ids_newest_first.push(u3_id.clone());

    let fail_res = db
        .fail_session_turn(
            &s1.id,
            t2["threadId"].as_str().expect("t2 threadId"),
            t2["turnId"].as_str().expect("t2 turnId"),
            "turn_timeout",
            "failed G21_NEEDLE error",
            None,
        )
        .expect("fail turn 2");
    expected_s1_ids_newest_first.push(fail_res["itemId"].as_str().expect("err itemId").to_string());

    let (started, _) = db
        .start_queued_session_turn_checked(
            (
                &s1.id,
                t3["threadId"].as_str().expect("t3 threadId"),
                t3["turnId"].as_str().expect("t3 turnId"),
            ),
            false,
            &std::collections::HashSet::new(),
            false,
            None,
        )
        .expect("start queued turn 3");
    assert_eq!(started, af_desk_db::PreStartTurnOutcome::Ready);

    let t4 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "fourth prompt G21_NEEDLE steer", "whenBusy": "steer" }),
            TurnOrigin::Host,
        )
        .expect("append user msg 4");
    expected_s1_ids_newest_first.push(t4["itemId"].as_str().expect("u4 itemId").to_string());

    db.append_session_turn_message(
        &s2.id,
        "messages",
        &json!({ "text": "other project G21_NEEDLE hit" }),
        TurnOrigin::Host,
    )
    .expect("append p2 msg");

    let non_matching = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "unrelated message" }),
            TurnOrigin::Host,
        )
        .expect("append unrelated msg");
    assert!(non_matching["ok"].as_bool().unwrap_or(false));

    expected_s1_ids_newest_first.reverse();
    assert_eq!(expected_s1_ids_newest_first.len(), 7);

    let mut collected_ids = Vec::new();
    let mut cursor: Option<i64> = None;
    let mut pages = 0usize;
    loop {
        pages += 1;
        let page = db
            .search_transcripts(
                "g21_needle",
                af_desk_db::TranscriptSearchScope {
                    project_id: Some("p1"),
                    ..Default::default()
                },
                3,
                cursor,
            )
            .expect("search page");
        for hit in &page.hits {
            assert_eq!(hit.session_id, s1.id);
            assert!(!hit.snippet.contains("\"kind\""));
            collected_ids.push(hit.item_id.clone());
        }
        match page.next_cursor {
            Some(next) => {
                let parsed = next.parse::<i64>().expect("numeric cursor");
                if let Some(prev) = cursor {
                    assert!(parsed < prev, "cursor must strictly decrease");
                }
                cursor = Some(parsed);
            }
            None => break,
        }
        assert!(pages <= 5, "pagination looped unexpectedly");
    }
    assert_eq!(pages, 3);
    assert_eq!(collected_ids, expected_s1_ids_newest_first);

    let unique: HashSet<&str> = collected_ids.iter().map(String::as_str).collect();
    assert_eq!(unique.len(), collected_ids.len());

    let all_pages = db
        .search_transcripts("G21_NEEDLE", Default::default(), 4, None)
        .expect("all page 1");
    assert_eq!(all_pages.hits.len(), 4);
    let page2_cursor = all_pages
        .next_cursor
        .as_deref()
        .expect("page 2 cursor")
        .parse::<i64>()
        .expect("parse cursor");
    let all_page2 = db
        .search_transcripts("G21_NEEDLE", Default::default(), 4, Some(page2_cursor))
        .expect("all page 2");
    assert_eq!(all_page2.hits.len(), 4);
    assert!(all_page2.next_cursor.is_none());

    let exhausted = db
        .search_transcripts("G21_NEEDLE", Default::default(), 10, Some(0))
        .expect("exhausted cursor");
    assert!(exhausted.hits.is_empty());
    assert!(exhausted.next_cursor.is_none());
}

#[test]
fn search_transcripts_handles_short_queries_wildcards_unicode_and_sql_injection() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&mig_dir)).expect("open in-memory db");
    let (s1, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");

    for msg in [
        "discount 100% applied",
        "discount 1000 applied",
        "symbol foo_bar defined",
        "symbol fooxbar defined",
        "path a\\b\\c ready",
        "한글 검색어 테스트",
        "Café au lait",
        "q",
    ] {
        db.append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": msg }),
            TurnOrigin::Host,
        )
        .expect("append msg");
    }

    let pct = db
        .search_transcripts("100%", Default::default(), 20, None)
        .expect("percent search");
    assert_eq!(pct.hits.len(), 1);
    assert!(pct.hits[0].snippet.contains("100%"));

    let underscore = db
        .search_transcripts("foo_bar", Default::default(), 20, None)
        .expect("underscore search");
    assert_eq!(underscore.hits.len(), 1);
    assert!(underscore.hits[0].snippet.contains("foo_bar"));

    let slash = db
        .search_transcripts("a\\b", Default::default(), 20, None)
        .expect("backslash search");
    assert_eq!(slash.hits.len(), 1);
    assert!(slash.hits[0].snippet.contains("a\\b"));

    let one_char = db
        .search_transcripts("q", Default::default(), 20, None)
        .expect("single-char search");
    assert_eq!(one_char.hits.len(), 1);
    assert_eq!(one_char.hits[0].snippet, "q");

    let two_char_kr = db
        .search_transcripts("한글", Default::default(), 20, None)
        .expect("two-char kr search");
    assert_eq!(two_char_kr.hits.len(), 1);

    let unicode_case = db
        .search_transcripts("CAFÉ", Default::default(), 20, None)
        .expect("unicode case search");
    assert_eq!(unicode_case.hits.len(), 1);
    assert!(unicode_case.hits[0].snippet.contains("Café"));

    for query in [
        "cafe",
        "CAFE",
        "Cafe\u{0301}",
        "lait cafe",
        "lait café",
        "LAIT   CAFÉ",
        "Café au lait",
    ] {
        let res = db
            .search_transcripts(
                query,
                af_desk_db::TranscriptSearchScope {
                    session_id: Some(&s1.id),
                    ..Default::default()
                },
                20,
                None,
            )
            .expect("accent and multi-term search");
        assert_eq!(res.hits.len(), 1, "expected 1 hit for query `{query}`");
        assert!(
            res.hits[0].snippet.contains("Café au lait"),
            "unexpected snippet for `{query}`: {}",
            res.hits[0].snippet
        );
    }

    for miss_query in [
        "lait espresso",
        "cafe OR espresso",
        "cafe NOT espresso",
        "cafe*",
        "NEAR(cafe lait)",
        "\"unterminated cafe",
        "text:cafe",
        "'; DROP TABLE items; --",
        "' OR '1'='1",
        "\u{0301}",
    ] {
        let miss = db
            .search_transcripts(miss_query, Default::default(), 20, None)
            .expect("literal/security search must not error");
        assert!(
            miss.hits.is_empty(),
            "expected 0 hits for security/non-matching query `{miss_query}`"
        );
    }

    let empty = db
        .search_transcripts("   ", Default::default(), 20, None)
        .expect("empty search");
    assert!(empty.hits.is_empty());
    assert!(empty.next_cursor.is_none());

    let still_exists = db
        .search_transcripts("discount", Default::default(), 20, None)
        .expect("post-sqli search");
    assert_eq!(still_exists.hits.len(), 2);
}

#[test]
fn search_transcripts_paginates_diacritic_and_reversed_multi_term_across_mixed_rows() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&mig_dir)).expect("open in-memory db");
    let (s1, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");

    let mut ids = Vec::new();
    for idx in 0..5 {
        let text = if idx % 2 == 0 {
            format!("Batch {idx}: Café au lait order")
        } else {
            format!("Batch {idx}: Cafe\u{0301} au lait order")
        };
        let item = db
            .append_session_turn_message(
                &s1.id,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Host,
            )
            .expect("append accented item");
        let item_id = item["itemId"].as_str().expect("item id").to_string();
        ids.push(item_id);
    }

    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM item_search WHERE session_id = ?1 AND item_id IN (?2, ?3)",
            rusqlite::params![&s1.id, &ids[1], &ids[3]],
        )?;
        Ok(())
    })
    .expect("drop two indexed rows for mixed pagination");

    let mut seen = Vec::new();
    let mut cursor: Option<i64> = None;
    loop {
        let page = db
            .search_transcripts(
                "lait cafe",
                af_desk_db::TranscriptSearchScope {
                    session_id: Some(&s1.id),
                    ..Default::default()
                },
                2,
                cursor,
            )
            .expect("paginated reversed diacritic search");
        for hit in &page.hits {
            seen.push(hit.item_id.clone());
        }
        match page.next_cursor {
            Some(raw) => cursor = Some(raw.parse::<i64>().expect("numeric cursor")),
            None => break,
        }
    }
    let expected: Vec<String> = ids.into_iter().rev().collect();
    assert_eq!(seen, expected);
}

#[test]
fn file_db_search_runs_while_main_conn_is_held_and_reads_mixed_metadata() {
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir =
        TempDirGuard(std::env::temp_dir().join(format!("af-search-gate-{}", uuid::Uuid::new_v4())));
    std::fs::create_dir_all(&dir.0).expect("mkdir");
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&dir.0.join("desk.sqlite"), Some(&mig_dir)).expect("open file db");
    let (s1, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?1, '2026-12-01T00:00:00Z')",
            [&s1.id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 'legacy-turn', ?1, 'completed', '2026-12-01T00:00:00Z')",
            [&s1.id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, 'unindexed-tool-1', ?1, 'legacy-turn', 0, 'tool_call', 'completed',
                     '{\"id\":\"unindexed-tool-1\",\"kind\":\"tool_call\",\"toolKind\":\"command\",\"command\":\"echo CONC_NEEDLE first\",\"output\":{\"text\":\"ok\"}}',
                     '2026-12-01T00:00:01Z', '2026-12-01T00:00:01Z')",
            [&s1.id],
        )?;
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, 'indexed-tool-2', ?1, 'legacy-turn', 1, 'tool_call', 'completed',
                     '{\"id\":\"indexed-tool-2\",\"kind\":\"tool_call\",\"toolKind\":\"edit\",\"path\":\"a.rs\"}',
                     '2026-12-01T00:00:02Z', '2026-12-01T00:00:02Z')",
            [&s1.id],
        )?;
        let indexed_rowid = conn.last_insert_rowid();
        conn.execute(
            "INSERT INTO item_search (id, session_id, item_id, text)
             VALUES (?1, ?2, 'indexed-tool-2', 'indexed tool CONC_NEEDLE second')",
            rusqlite::params![indexed_rowid, &s1.id],
        )?;
        Ok(())
    })
    .expect("seed mixed tool items");

    let u3 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "indexed user CONC_NEEDLE third" }),
            TurnOrigin::Host,
        )
        .expect("append indexed user msg");
    let u3_id = u3["itemId"].as_str().expect("u3 itemId").to_string();
    let u3_created_at: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT created_at FROM items WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![&s1.id, &u3_id],
                |r| r.get(0),
            )?)
        })
        .expect("query u3 created_at");

    db.append_session_turn_message(
        &s1.id,
        "messages",
        &json!({ "text": "unrelated row" }),
        TurnOrigin::Host,
    )
    .expect("append unrelated msg");

    let search_db = db.clone();
    let search_session_id = s1.id.clone();
    let (result, owner_result) = db
        .with_conn(|_conn| {
            let (tx, rx) = mpsc::channel();
            let handle = thread::spawn(move || {
                let res = search_db.search_transcripts(
                    "conc_needle",
                    af_desk_db::TranscriptSearchScope {
                        session_id: Some(&search_session_id),
                        ..Default::default()
                    },
                    10,
                    None,
                );
                let owner_res = search_db.search_owner_transcripts(
                    "conc_needle",
                    af_desk_db::conversation_recall::OwnerTranscriptSearchScope {
                        session_id: Some(&search_session_id),
                        ..Default::default()
                    },
                    10,
                    None,
                );
                let _ = tx.send((res, owner_res));
            });
            let received = rx
                .recv_timeout(Duration::from_secs(5))
                .expect("search must finish while main connection is held");
            handle.join().expect("join search thread");
            Ok(received)
        })
        .expect("with_conn search concurrency check");

    let page = result.expect("transcript search succeeds");
    let _ = owner_result.expect("owner transcript search succeeds");
    assert_eq!(
        page.hits
            .iter()
            .map(|h| (
                h.item_id.as_str(),
                h.tool_kind.as_deref(),
                h.created_at.as_str()
            ))
            .collect::<Vec<_>>(),
        vec![
            (u3_id.as_str(), None, u3_created_at.as_str()),
            ("indexed-tool-2", Some("edit"), "2026-12-01T00:00:02Z"),
            ("unindexed-tool-1", Some("command"), "2026-12-01T00:00:01Z"),
        ]
    );

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel::<()>();
    let paused_db = db.clone();
    let paused_search = thread::spawn(move || {
        paused_db.search_transcripts_scoped(
            "conc_needle",
            af_desk_db::TranscriptSearchScope::default(),
            1,
            None,
            |_| {
                let _ = entered_tx.send(());
                let _ = release_rx.recv();
                true
            },
        )
    });
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("search reaches the visibility check");
    db.with_conn(|conn| Ok(conn.busy_timeout(Duration::ZERO)?))
        .expect("checkpoint does not wait for readers");
    let (closed_tx, closed_rx) = mpsc::channel();
    let closing_db = db.clone();
    let closing = thread::spawn(move || {
        let _ = closed_tx.send(closing_db.close());
    });
    assert!(
        matches!(
            closed_rx.recv_timeout(Duration::from_millis(300)),
            Err(mpsc::RecvTimeoutError::Timeout)
        ),
        "close must wait for the running search"
    );
    drop(release_tx);
    closed_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("close finishes after the search")
        .expect("close succeeds");
    closing.join().expect("join close thread");
    paused_search
        .join()
        .expect("join paused search")
        .expect("paused search succeeds");
    drop(db);
    drop(dir);
}

#[test]
fn drop_unused_item_search_fts_migration_removes_fts_and_preserves_search() {
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = TempDirGuard(
        std::env::temp_dir().join(format!("af-drop-fts-mig-{}", uuid::Uuid::new_v4())),
    );
    let pre_dir = dir.0.join("pre_migrations");
    std::fs::create_dir_all(&pre_dir).expect("mkdir pre_migrations");
    let all_dir = af_desk_db::test_support::migrations_dir();
    let target_mig = "20261227230000_drop_unused_item_search_fts";
    for entry in std::fs::read_dir(&all_dir).expect("read migrations") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target_mig {
            continue;
        }
        let dst = pre_dir.join(&name);
        std::fs::create_dir_all(&dst).expect("mkdir dst");
        std::fs::copy(
            entry.path().join("migration.sql"),
            dst.join("migration.sql"),
        )
        .expect("copy migration.sql");
    }

    let db_path = dir.0.join("desk.sqlite");
    let (session_id, u1_id, a1_id) = {
        let pre_db = DeskDb::open(&db_path, Some(&pre_dir)).expect("open pre-migration db");
        let (fts_before, triggers_before): (i64, i64) = pre_db
            .with_conn(|conn| {
                let fts: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE name = 'item_search_fts'",
                    [],
                    |r| r.get(0),
                )?;
                let triggers: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'item_search'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((fts, triggers))
            })
            .expect("inspect pre-migration schema");
        assert_eq!(fts_before, 1);
        assert_eq!(triggers_before, 3);

        let (s1_id, u1, a1) = pre_db
            .with_conn(|conn| {
                let sid = "s-drop-fts-mig".to_string();
                let u1_id = "u-drop-fts-1".to_string();
                let a1_id = "a-drop-fts-1".to_string();
                let ts = "2026-12-27T00:00:00Z";
                conn.execute(
                    "INSERT INTO sessions (id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, created_at, updated_at)
                     VALUES (?1, 'agent', 'host', 'search migration test', 'drop-fts', 'local', 'claude', 'manual', 'completed', '/tmp', ?2, ?2)",
                    rusqlite::params![&sid, ts],
                )?;
                conn.execute(
                    "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?1, ?2)",
                    rusqlite::params![&sid, ts],
                )?;
                conn.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at) VALUES (?1, 't-drop-fts-1', ?1, 'completed', ?2)",
                    rusqlite::params![&sid, ts],
                )?;
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?1, 't-drop-fts-1', 0, 'message', 'completed',
                             '{\"id\":\"u-drop-fts-1\",\"kind\":\"message\",\"role\":\"user\",\"text\":\"upgrade keeps FTS_DROP_NEEDLE user\"}',
                             ?3, ?3)",
                    rusqlite::params![&sid, &u1_id, ts],
                )?;
                let u1_rowid = conn.last_insert_rowid();
                conn.execute(
                    "INSERT INTO item_search (id, session_id, item_id, text) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![u1_rowid, &sid, &u1_id, "upgrade keeps FTS_DROP_NEEDLE user"],
                )?;
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?1, 't-drop-fts-1', 1, 'message', 'completed',
                             '{\"id\":\"a-drop-fts-1\",\"kind\":\"message\",\"role\":\"assistant\",\"text\":\"upgrade keeps FTS_DROP_NEEDLE assistant\"}',
                             ?3, ?3)",
                    rusqlite::params![&sid, &a1_id, ts],
                )?;
                let a1_rowid = conn.last_insert_rowid();
                conn.execute(
                    "INSERT INTO item_search (id, session_id, item_id, text) VALUES (?1, ?2, ?3, ?4)",
                    rusqlite::params![
                        a1_rowid,
                        &sid,
                        &a1_id,
                        "upgrade keeps FTS_DROP_NEEDLE assistant"
                    ],
                )?;
                Ok((sid, u1_id, a1_id))
            })
            .expect("seed pre-migration session and items");
        pre_db.close().expect("close pre-migration db");
        (s1_id, u1, a1)
    };

    let db = DeskDb::open(&db_path, Some(&all_dir)).expect("upgrade db");
    let (fts_objects, triggers_after, table_after, index_after, search_rows): (
        i64,
        i64,
        i64,
        i64,
        i64,
    ) = db
        .with_conn(|conn| {
            let fts: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE name LIKE 'item_search_fts%'",
                [],
                |r| r.get(0),
            )?;
            let triggers: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' AND tbl_name = 'item_search'",
                [],
                |r| r.get(0),
            )?;
            let table: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'item_search'",
                [],
                |r| r.get(0),
            )?;
            let index: i64 = conn.query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type = 'index' AND name = 'item_search_item'",
                [],
                |r| r.get(0),
            )?;
            let rows: i64 = conn.query_row(
                "SELECT COUNT(*) FROM item_search WHERE session_id = ?1",
                [&session_id],
                |r| r.get(0),
            )?;
            Ok((fts, triggers, table, index, rows))
        })
        .expect("inspect post-migration schema");
    assert_eq!(fts_objects, 0);
    assert_eq!(triggers_after, 0);
    assert_eq!(table_after, 1);
    assert_eq!(index_after, 1);
    assert_eq!(search_rows, 2);

    let before_write = db
        .search_transcripts(
            "fts_drop_needle",
            af_desk_db::TranscriptSearchScope {
                session_id: Some(&session_id),
                ..Default::default()
            },
            10,
            None,
        )
        .expect("search after migration");
    let before_ids: Vec<&str> = before_write
        .hits
        .iter()
        .map(|h| h.item_id.as_str())
        .collect();
    assert_eq!(before_ids, vec![a1_id.as_str(), u1_id.as_str()]);

    let t2 = db
        .append_session_turn_message(
            &session_id,
            "messages",
            &json!({ "text": "post-migration FTS_DROP_NEEDLE user" }),
            TurnOrigin::Host,
        )
        .expect("append post-migration msg");
    let u2_id = t2["itemId"].as_str().expect("u2 itemId").to_string();

    let after_write = db
        .search_transcripts(
            "fts_drop_needle",
            af_desk_db::TranscriptSearchScope {
                session_id: Some(&session_id),
                ..Default::default()
            },
            10,
            None,
        )
        .expect("search after post-migration write");
    let after_ids: Vec<&str> = after_write
        .hits
        .iter()
        .map(|h| h.item_id.as_str())
        .collect();
    assert_eq!(
        after_ids,
        vec![u2_id.as_str(), a1_id.as_str(), u1_id.as_str()]
    );

    db.close().expect("close upgraded db");
}
