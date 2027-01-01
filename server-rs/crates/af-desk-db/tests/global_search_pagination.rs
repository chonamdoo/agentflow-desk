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
        let legacy_rowid = conn.last_insert_rowid();
        conn.execute(
            "UPDATE item_search_bigram_state SET unindexed_upper_rowid = ?1, target_rowid = ?1, done = 0 WHERE id = 1",
            [legacy_rowid],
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
        let max_rowid: i64 = conn.query_row("SELECT COALESCE(MAX(rowid), 0) FROM items", [], |r| r.get(0))?;
        conn.execute(
            "UPDATE item_search_bigram_state SET unindexed_upper_rowid = ?1, target_rowid = ?1, done = 0 WHERE id = 1",
            [max_rowid],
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
        conn.execute(
            "UPDATE item_search_bigram_state SET unindexed_upper_rowid = ?1, target_rowid = ?1, done = 0 WHERE id = 1",
            [indexed_rowid],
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
    let up_to_target_dir = dir.0.join("target_migrations");
    std::fs::create_dir_all(&pre_dir).expect("mkdir pre_migrations");
    std::fs::create_dir_all(&up_to_target_dir).expect("mkdir target_migrations");
    let all_dir = af_desk_db::test_support::migrations_dir();
    let target_mig = "20261227230000_drop_unused_item_search_fts";
    for entry in std::fs::read_dir(&all_dir).expect("read migrations") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() > target_mig {
            continue;
        }
        let target_dst = up_to_target_dir.join(&name);
        std::fs::create_dir_all(&target_dst).expect("mkdir target_dst");
        std::fs::copy(
            entry.path().join("migration.sql"),
            target_dst.join("migration.sql"),
        )
        .expect("copy target migration.sql");
        if name_str.as_ref() == target_mig {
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

    let db = DeskDb::open(&db_path, Some(&up_to_target_dir)).expect("upgrade db");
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

    db.close().expect("close pre-bigram upgraded db");

    let db = DeskDb::open(&db_path, Some(&all_dir)).expect("upgrade db to head");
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

#[test]
fn bigram_index_matches_full_scan_for_random_multilingual_queries_and_detects_corruption() {
    struct Lcg(u64);
    impl Lcg {
        fn next_u64(&mut self) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            self.0
        }
        fn pick<'a>(&mut self, items: &'a [&'a str]) -> &'a str {
            let idx = (self.next_u64() as usize) % items.len();
            items[idx]
        }
    }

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
            &json!({ "projectId": "p1", "provider": "claude", "cwd": "/tmp/alpha" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let (s2, _) = db
        .create_session(
            &json!({ "projectId": "p2", "provider": "claude", "cwd": "/tmp/beta" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");

    let vocab = [
        "검색",
        "설정",
        "한글",
        "뷁힇",
        "모듈",
        "알림",
        "대화",
        "파일",
        "session",
        "alpha",
        "beta",
        "error",
        "status",
        "query",
        "Café",
        "Cafe\u{0301}",
        "Straße",
        "æther",
        "œuvre",
        "ёлка",
        "йод",
        "🔥",
        "🚀",
        "🧪",
        "🎯",
        "🔥검색",
        "100%",
        "foo_bar",
        "a\\b",
        "\"quoted\"",
        "OR",
        "AND",
        "NOT",
        "NEAR",
        "q",
        "한",
        "\u{0301}",
        "'; DROP TABLE items; --",
    ];
    let mut rng = Lcg(0x4632_2026_1230_0001);
    let mut target_item_rowid = None;
    let mut target_item_id = String::new();
    for idx in 0..160usize {
        let sid = if idx % 3 == 0 { &s2.id } else { &s1.id };
        let wc = 3 + ((rng.next_u64() as usize) % 6);
        let mut parts = Vec::with_capacity(wc + 1);
        for _ in 0..wc {
            parts.push(rng.pick(&vocab).to_string());
        }
        if idx == 77 {
            parts.push("CORRUPT_CANARY_4632".to_string());
        }
        let text = parts.join(" ");
        let item = db
            .append_session_turn_message(
                sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Host,
            )
            .expect("append item");
        if idx == 77 {
            target_item_id = item["itemId"].as_str().expect("itemId").to_string();
            target_item_rowid = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2",
                        rusqlite::params![sid, &target_item_id],
                        |r| r.get::<_, i64>(0),
                    )?)
                })
                .ok();
        }
    }

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-20T00:00:00Z' WHERE id = ?1",
            [&s2.id],
        )?;
        Ok(())
    })
    .expect("archive s2");

    let reference_search = |q: &str, exclude_archived: bool| -> Vec<String> {
        let matcher = af_desk_db::validation::SearchQueryMatcher::new(q);
        db.with_conn(|conn| {
            let sql = if exclude_archived {
                "SELECT i.rowid, i.id, isrc.text, i.kind, i.data
                 FROM items i
                 JOIN sessions s ON s.id = i.session_id
                 LEFT JOIN item_search isrc ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                 WHERE TRIM(s.role) IN ('orchestrator', 'pm', 'agent', 'worker')
                   AND s.deleted_at IS NULL AND s.archived_at IS NULL
                 ORDER BY i.rowid DESC"
            } else {
                "SELECT i.rowid, i.id, isrc.text, i.kind, i.data
                 FROM items i
                 JOIN sessions s ON s.id = i.session_id
                 LEFT JOIN item_search isrc ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                 WHERE TRIM(s.role) IN ('orchestrator', 'pm', 'agent', 'worker')
                   AND s.deleted_at IS NULL
                 ORDER BY i.rowid DESC"
            };
            let mut stmt = conn.prepare(sql)?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, Option<String>>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, String>(4)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (iid, indexed_text, kind, data) = row?;
                let text = indexed_text.unwrap_or_else(|| {
                    af_desk_db::read::extract_item_search_text_from_raw(&kind, &data)
                });
                if matcher.matches(&text) {
                    out.push(iid);
                }
            }
            Ok(out)
        })
        .expect("reference scan")
    };

    let fixed_queries = [
        "검색",
        "뷁힇",
        "cafe",
        "Cafe\u{0301}",
        "strasse",
        "aether",
        "oeuvre",
        "елка",
        "🔥",
        "🔥검색",
        "100%",
        "foo_bar",
        "a\\b",
        "\"quoted\"",
        "OR",
        "AND NOT",
        "q",
        "한",
        "\u{0301}",
        "'; DROP TABLE items; --",
        "nonexistent_token_4632",
        "alpha 검색",
        "검색 🔥",
    ];
    let mut queries: Vec<String> = fixed_queries.iter().map(|s| (*s).to_string()).collect();
    for _ in 0..40 {
        let terms = 1 + ((rng.next_u64() as usize) % 3);
        let q = (0..terms)
            .map(|_| rng.pick(&vocab))
            .collect::<Vec<_>>()
            .join(" ");
        queries.push(q);
    }

    for (q_idx, q) in queries.iter().enumerate() {
        let exclude_archived = q_idx % 2 == 0;
        let expected = reference_search(q, exclude_archived);
        let mut actual = Vec::new();
        let mut cursor: Option<i64> = None;
        for _ in 0..30 {
            let page = db
                .search_transcripts(
                    q,
                    af_desk_db::TranscriptSearchScope {
                        exclude_archived,
                        ..Default::default()
                    },
                    7,
                    cursor,
                )
                .expect("indexed paginated search");
            for hit in &page.hits {
                actual.push(hit.item_id.clone());
            }
            match page.next_cursor {
                Some(raw) => {
                    let parsed = raw.parse::<i64>().expect("numeric cursor");
                    if let Some(prev) = cursor {
                        assert!(parsed < prev);
                    }
                    cursor = Some(parsed);
                }
                None => break,
            }
        }
        assert_eq!(
            actual, expected,
            "mismatch for query `{q}` (exclude_archived={exclude_archived})"
        );
    }

    let canary_before = db
        .search_transcripts("CORRUPT_CANARY_4632", Default::default(), 10, None)
        .expect("canary search before corruption");
    assert_eq!(canary_before.hits.len(), 1);
    assert_eq!(canary_before.hits[0].item_id, target_item_id);

    let inv_rowid =
        af_desk_db::search_index::MAX_SEARCH_ROWID - target_item_rowid.expect("canary rowid");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM item_search_bigram_fts WHERE rowid = ?1",
            [inv_rowid],
        )?;
        conn.execute(
            "DELETE FROM item_search_trigram_fts WHERE rowid = ?1",
            [inv_rowid],
        )?;
        Ok(())
    })
    .expect("corrupt index");

    let canary_after = db
        .search_transcripts("CORRUPT_CANARY_4632", Default::default(), 10, None)
        .expect("canary search after corruption");
    assert!(canary_after.hits.is_empty());
    assert_eq!(
        reference_search("CORRUPT_CANARY_4632", false),
        vec![target_item_id]
    );
}

#[test]
fn item_search_bigram_backfill_resumes_after_restart_and_never_misses_rows() {
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = TempDirGuard(
        std::env::temp_dir().join(format!("af-bigram-backfill-{}", uuid::Uuid::new_v4())),
    );
    let pre_dir = dir.0.join("pre_migrations");
    std::fs::create_dir_all(&pre_dir).expect("mkdir pre_migrations");
    let all_dir = af_desk_db::test_support::migrations_dir();
    let target_mig = "20261230100000_item_search_bigram_fts";
    for entry in std::fs::read_dir(&all_dir).expect("read migrations") {
        let entry = entry.expect("entry");
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        if !entry.file_type().expect("type").is_dir() || name_str.as_ref() == target_mig {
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
    let mut expected_ids = Vec::new();
    let (s1_id, s2_id) = {
        let pre_db = DeskDb::open(&db_path, Some(&pre_dir)).expect("open pre-migration db");
        let (s1, _) = pre_db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/a" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s1");
        let (s2, _) = pre_db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp/b" }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create s2");
        for idx in 0..30usize {
            let sid = if idx % 5 == 0 { &s2.id } else { &s1.id };
            let text = format!("legacy row {idx} 검색 RESTART_NEEDLE Café");
            let item = pre_db
                .append_session_turn_message(
                    sid,
                    "messages",
                    &json!({ "text": text }),
                    TurnOrigin::Host,
                )
                .expect("append legacy item");
            expected_ids.push(item["itemId"].as_str().expect("itemId").to_string());
        }
        pre_db.close().expect("close pre-migration db");
        (s1.id, s2.id)
    };

    let collect_all = |db: &DeskDb, q: &str, limit: usize| -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<i64> = None;
        for _ in 0..40 {
            let page = db
                .search_transcripts(q, Default::default(), limit, cursor)
                .expect("search page");
            for h in &page.hits {
                out.push(h.item_id.clone());
            }
            match page.next_cursor {
                Some(raw) => cursor = Some(raw.parse::<i64>().expect("cursor")),
                None => break,
            }
        }
        out
    };

    {
        let db = DeskDb::open(&db_path, Some(&all_dir)).expect("upgrade db");
        let initial = db
            .item_search_backfill_state()
            .expect("read initial state")
            .expect("state row exists");
        assert_eq!(initial.unindexed_upper_rowid, 30);
        assert_eq!(initial.target_rowid, 30);
        assert!(!initial.done);

        for idx in 30..33usize {
            let text = format!("live row {idx} 검색 RESTART_NEEDLE Café");
            let item = db
                .append_session_turn_message(
                    &s1_id,
                    "messages",
                    &json!({ "text": text }),
                    TurnOrigin::Host,
                )
                .expect("append live item");
            expected_ids.push(item["itemId"].as_str().expect("itemId").to_string());
        }

        let step1 = db
            .try_run_item_search_backfill_batch(10)
            .expect("run batch 1")
            .expect("conn available");
        assert_eq!(step1.indexed_rows, 10);
        assert_eq!(step1.unindexed_upper_rowid, 20);
        assert!(!step1.done);

        let rev_expected: Vec<String> = expected_ids.iter().rev().cloned().collect();
        assert_eq!(collect_all(&db, "RESTART_NEEDLE", 4), rev_expected);
        assert_eq!(collect_all(&db, "검색", 5), rev_expected);
        assert_eq!(collect_all(&db, "cafe", 6), rev_expected);

        let scoped = db
            .search_transcripts_scoped("검색", Default::default(), 50, None, |proj| {
                proj.is_some_and(|p| p == "nope")
            })
            .expect("scoped search during backfill");
        assert!(scoped.hits.is_empty());

        db.close().expect("simulate restart close");
    }

    {
        let db = DeskDb::open(&db_path, Some(&all_dir)).expect("reopen db after restart");
        let resumed = db
            .item_search_backfill_state()
            .expect("read resumed state")
            .expect("state row exists");
        assert_eq!(resumed.unindexed_upper_rowid, 20);
        assert_eq!(resumed.target_rowid, 30);
        assert!(!resumed.done);

        let mut batches = 0usize;
        loop {
            batches += 1;
            let step = db
                .try_run_item_search_backfill_batch(10)
                .expect("resume batch")
                .expect("conn available");
            if step.done {
                assert_eq!(step.unindexed_upper_rowid, 0);
                break;
            }
            assert!(batches < 10);
        }
        assert!(batches <= 3);

        let rev_expected: Vec<String> = expected_ids.iter().rev().cloned().collect();
        assert_eq!(collect_all(&db, "RESTART_NEEDLE", 4), rev_expected);
        assert_eq!(collect_all(&db, "검색", 5), rev_expected);
        assert_eq!(collect_all(&db, "cafe", 6), rev_expected);

        let s2_rowids: Vec<i64> = db
            .with_conn(|conn| {
                let mut stmt = conn.prepare("SELECT rowid FROM items WHERE session_id = ?1")?;
                let rows = stmt.query_map([&s2_id], |r| r.get(0))?;
                rows.collect::<Result<Vec<_>, _>>().map_err(Into::into)
            })
            .expect("s2 rowids");
        assert_eq!(s2_rowids.len(), 6);
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = 'completed' WHERE id = ?1",
                [&s2_id],
            )?;
            conn.execute(
                "UPDATE turns SET status = 'completed' WHERE session_id = ?1",
                [&s2_id],
            )?;
            Ok(())
        })
        .expect("mark s2 completed");
        db.delete_session(&s2_id, |_| None).expect("delete s2");
        for _ in 0..10 {
            let (_, done) = db
                .try_run_session_purge_batch(&s2_id, 50)
                .expect("purge s2")
                .expect("conn free");
            if done {
                break;
            }
        }
        let s2_after = db
            .search_transcripts(
                "RESTART_NEEDLE",
                af_desk_db::TranscriptSearchScope {
                    session_id: Some(&s2_id),
                    ..Default::default()
                },
                20,
                None,
            )
            .expect("search purged s2");
        assert!(s2_after.hits.is_empty());
        let expr =
            af_desk_db::search_index::build_bigram_match_expr(&["restart_needle".to_string()])
                .expect("bigram expr");
        let stale_fts: i64 = db
            .with_conn(|conn| {
                let mut count = 0i64;
                for rid in &s2_rowids {
                    let inv = af_desk_db::search_index::MAX_SEARCH_ROWID - *rid;
                    let c: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM item_search_bigram_fts WHERE item_search_bigram_fts MATCH ?1 AND rowid = ?2",
                        rusqlite::params![&expr, inv],
                        |r| r.get(0),
                    )?;
                    count += c;
                }
                Ok(count)
            })
            .expect("check stale fts rows");
        assert_eq!(stale_fts, 0);
        db.close().expect("close db");
    }
}

#[test]
fn bigram_index_finds_live_question_answer_and_completion_check_retry_prompt_when_done() {
    use af_desk_db::bot_approvals::CreateLiveSessionQuestionInput;
    use af_desk_db::completion_checks::{
        CompletionCheckFailureSummary, CreateCompletionCheckChainInput, EnqueueRetryTurnInput,
        EnqueueRetryTurnOutcome, TryStartCheckOutcome,
    };

    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open_in_memory(Some(&mig_dir)).expect("open in-memory db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
             VALUES ('p1', 'local', 'Alpha', 'alpha', '/tmp/alpha', '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed project");
    let (s1, _) = db
        .create_session(
            &json!({ "projectId": "p1", "provider": "claude", "cwd": "/tmp/alpha" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let t1 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "initial turn prompt" }),
            TurnOrigin::Host,
        )
        .expect("append initial turn");
    let thread_id = t1["threadId"].as_str().expect("threadId").to_string();
    let turn_id = t1["turnId"].as_str().expect("turnId").to_string();

    let state = db
        .item_search_backfill_state()
        .expect("state")
        .expect("state row");
    assert!(state.done);

    let (created_q, _) = db
        .create_live_session_user_question_unless_estopped(&CreateLiveSessionQuestionInput {
            session_id: &s1.id,
            turn_id: &turn_id,
            request_id: "req-search-q1",
            title: "question title",
            body: "question body",
            questions: &[json!({
                "id": "q1",
                "header": "Q_HEADER_4632",
                "question": "Q_PROMPT_UNIQUE_4632 어떤 색을 원하나요?",
                "options": [{ "label": "A_REPLY_UNIQUE_4632" }, { "label": "초록" }],
            })],
            provider_asks_questions: |_| true,
        })
        .expect("create live question");

    let q_hit = db
        .search_transcripts("Q_PROMPT_UNIQUE_4632", Default::default(), 10, None)
        .expect("search live question");
    assert_eq!(q_hit.hits.len(), 1);
    assert_eq!(q_hit.hits[0].item_id, created_q.item_id);

    db.settle_session_inbox_request(
        &s1.id,
        "req-search-q1",
        &json!({
            "kind": "answer",
            "answers": { "q1": ["A_REPLY_UNIQUE_4632"] }
        }),
    )
    .expect("settle question answer");

    let a_hit = db
        .search_transcripts("A_REPLY_UNIQUE_4632", Default::default(), 10, None)
        .expect("search settled answer");
    assert_eq!(a_hit.hits.len(), 1);
    assert_eq!(a_hit.hits[0].item_id, created_q.item_id);

    db.complete_session_turn(&s1.id, &thread_id, &turn_id, "done", None, None)
        .expect("complete turn");

    let chain = db
        .create_completion_check_chain(CreateCompletionCheckChainInput {
            project_id: "p1",
            session_id: &s1.id,
            origin_turn_id: &turn_id,
            origin_thread_id: &thread_id,
            commands_hash: "hash-4632",
            code_fingerprint: Some("fp-0"),
            origin_elevation_grant: "owner",
            origin_autonomy: "full",
            initial_close: None,
        })
        .expect("create chain")
        .expect("chain record");
    assert!(matches!(
        db.try_start_completion_check(&chain.id, None)
            .expect("start check"),
        TryStartCheckOutcome::Started(_)
    ));
    let failure = CompletionCheckFailureSummary {
        index: 0,
        command: "echo fail".to_string(),
        exit_code: Some(1),
        timed_out: false,
        log_tail_bytes: 4,
    };
    let auto_turn_id = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &chain.id,
            expected_returned_count: 0,
            code_fingerprint: "fp-1",
            stable_code_fingerprint: Some("fp-1"),
            failure_signature: "sig-1",
            failures: &[failure],
            prompt: "RETRY_PROMPT_UNIQUE_4632 다시 확인해 주세요",
            origin_thread_id: &thread_id,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue retry")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected retry turn"),
    };
    let retry_hit = db
        .search_transcripts("RETRY_PROMPT_UNIQUE_4632", Default::default(), 10, None)
        .expect("search retry prompt");
    assert_eq!(retry_hit.hits.len(), 1);
    assert!(!auto_turn_id.is_empty());

    let retry_item_id = retry_hit.hits[0].item_id.clone();
    let retry_item_rowid: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![&s1.id, &retry_item_id],
                |r| r.get(0),
            )?)
        })
        .expect("retry item rowid");
    let cancelled = db
        .close_completion_check_missing_reference(&chain.id)
        .expect("close chain");
    assert!(cancelled.is_some());
    let after_cancel = db
        .search_transcripts("RETRY_PROMPT_UNIQUE_4632", Default::default(), 10, None)
        .expect("search cancelled retry prompt");
    assert!(after_cancel.hits.is_empty());
    let remaining_search: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search WHERE session_id = ?1 AND item_id = ?2",
                rusqlite::params![&s1.id, &retry_item_id],
                |r| r.get(0),
            )?)
        })
        .expect("count item_search");
    assert_eq!(remaining_search, 0);
    let expr =
        af_desk_db::search_index::build_bigram_match_expr(
            &["retry_prompt_unique_4632".to_string()],
        )
        .expect("bigram expr");
    let inv_retry = af_desk_db::search_index::MAX_SEARCH_ROWID - retry_item_rowid;
    let remaining_fts: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search_bigram_fts WHERE item_search_bigram_fts MATCH ?1 AND rowid = ?2",
                rusqlite::params![&expr, inv_retry],
                |r| r.get(0),
            )?)
        })
        .expect("count retry fts row");
    assert_eq!(remaining_fts, 0);
}

#[test]
fn bigram_index_delete_uses_items_rowid_not_item_search_id_and_survives_vacuum() {
    struct TempDirGuard(std::path::PathBuf);
    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    let dir = TempDirGuard(
        std::env::temp_dir().join(format!("af-bigram-rowid-vac-{}", uuid::Uuid::new_v4())),
    );
    std::fs::create_dir_all(&dir.0).expect("mkdir");
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&dir.0.join("desk.sqlite"), Some(&mig_dir)).expect("open db");

    let (s1, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp/a" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let (s2, _) = db
        .create_session(
            &json!({ "provider": "claude", "cwd": "/tmp/b" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");

    let m1 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "s1 victim COLLIDE_SRC_4632" }),
            TurnOrigin::Host,
        )
        .expect("append s1");
    let m1_id = m1["itemId"].as_str().expect("m1 id").to_string();
    db.complete_session_turn(
        &s1.id,
        m1["threadId"].as_str().expect("th1"),
        m1["turnId"].as_str().expect("tu1"),
        "s1 reply VACUUM_KEEP_A",
        None,
        None,
    )
    .expect("complete s1");

    let m2 = db
        .append_session_turn_message(
            &s2.id,
            "messages",
            &json!({ "text": "s2 innocent SURVIVOR_4632 VACUUM_KEEP_B" }),
            TurnOrigin::Host,
        )
        .expect("append s2");
    let m2_id = m2["itemId"].as_str().expect("m2 id").to_string();

    let (m1_rowid, m2_rowid): (i64, i64) = db
        .with_conn(|conn| {
            let r1: i64 = conn.query_row(
                "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![&s1.id, &m1_id],
                |r| r.get(0),
            )?;
            let r2: i64 = conn.query_row(
                "SELECT rowid FROM items WHERE session_id = ?1 AND id = ?2",
                rusqlite::params![&s2.id, &m2_id],
                |r| r.get(0),
            )?;
            conn.execute(
                "UPDATE item_search SET id = ?1 WHERE session_id = ?2 AND item_id = ?3",
                rusqlite::params![999_001i64, &s1.id, &m1_id],
            )?;
            conn.execute(
                "UPDATE item_search SET id = ?1 WHERE session_id = ?2 AND item_id = ?3",
                rusqlite::params![999_002i64, &s2.id, &m2_id],
            )?;
            conn.execute(
                "INSERT INTO item_search (id, session_id, item_id, text)
                 VALUES (?1, ?2, 'orphan-colliding-item', 'orphan text')",
                rusqlite::params![r2, &s1.id],
            )?;
            Ok((r1, r2))
        })
        .expect("inject colliding item_search.id");
    assert_ne!(m1_rowid, m2_rowid);

    db.with_conn(|conn| {
        af_desk_db::write_sessions::sync_item_search_by_id_on_conn(
            conn,
            &s1.id,
            "orphan-colliding-item",
        )
    })
    .expect("sync missing orphan item");

    let survivor_after_sync = db
        .search_transcripts("SURVIVOR_4632", Default::default(), 10, None)
        .expect("search survivor after orphan sync");
    assert_eq!(survivor_after_sync.hits.len(), 1);
    assert_eq!(survivor_after_sync.hits[0].item_id, m2_id);

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO item_search (id, session_id, item_id, text)
             VALUES (?1, ?2, 'orphan-purge-item', 'orphan purge')",
            rusqlite::params![m2_rowid, &s1.id],
        )?;
        Ok(())
    })
    .expect("insert orphan purge colliding row");

    db.delete_session(&s1.id, |_| None).expect("delete s1");
    for _ in 0..10 {
        let (_, done) = db
            .try_run_session_purge_batch(&s1.id, 50)
            .expect("purge s1")
            .expect("conn free");
        if done {
            break;
        }
    }

    let survivor_after_purge = db
        .search_transcripts("SURVIVOR_4632", Default::default(), 10, None)
        .expect("search survivor after purge");
    assert_eq!(survivor_after_purge.hits.len(), 1);
    assert_eq!(survivor_after_purge.hits[0].item_id, m2_id);

    db.with_conn(|conn| Ok(conn.execute_batch("VACUUM;")?))
        .expect("vacuum db");

    let survivor_after_vacuum = db
        .search_transcripts("SURVIVOR_4632", Default::default(), 10, None)
        .expect("search survivor after vacuum");
    assert_eq!(survivor_after_vacuum.hits.len(), 1);
    assert_eq!(survivor_after_vacuum.hits[0].item_id, m2_id);
    db.close().expect("close db");
}

#[test]
fn bigram_index_scoped_common_query_matches_full_scan_and_paginates() {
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
            &json!({ "projectId": "p1", "provider": "claude", "cwd": "/tmp/alpha" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let (s2, _) = db
        .create_session(
            &json!({ "projectId": "p2", "provider": "claude", "cwd": "/tmp/beta" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");

    let mut p1_expected = Vec::new();
    let mut s2_expected = Vec::new();
    for idx in 0..320usize {
        let (sid, is_p1) = if idx % 8 == 0 {
            (&s2.id, false)
        } else {
            (&s1.id, true)
        };
        let extra = if idx == 42 { " RARE_SCOPED_4632" } else { "" };
        let text = format!("row {idx} error common 검색{extra}");
        let item = db
            .append_session_turn_message(
                sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Host,
            )
            .expect("append item");
        let iid = item["itemId"].as_str().expect("itemId").to_string();
        if is_p1 {
            p1_expected.push(iid);
        } else {
            s2_expected.push(iid);
        }
    }
    p1_expected.reverse();
    s2_expected.reverse();

    let collect_scope = |q: &str, scope: af_desk_db::TranscriptSearchScope<'_>| -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<i64> = None;
        for _ in 0..40 {
            let page_scope = af_desk_db::TranscriptSearchScope {
                project_id: scope.project_id,
                session_id: scope.session_id,
                role: scope.role,
                exclude_archived: scope.exclude_archived,
                restricted_scope: scope.restricted_scope,
            };
            let page = db
                .search_transcripts(q, page_scope, 17, cursor)
                .expect("scoped search page");
            for h in &page.hits {
                out.push(h.item_id.clone());
            }
            match page.next_cursor {
                Some(raw) => cursor = Some(raw.parse::<i64>().expect("cursor")),
                None => break,
            }
        }
        out
    };

    assert_eq!(
        collect_scope(
            "error",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            }
        ),
        p1_expected
    );
    assert_eq!(
        collect_scope(
            "error",
            af_desk_db::TranscriptSearchScope {
                session_id: Some(&s2.id),
                ..Default::default()
            }
        ),
        s2_expected
    );
    assert_eq!(
        collect_scope(
            "RARE_SCOPED_4632",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            }
        )
        .len(),
        1
    );
    assert!(
        collect_scope(
            "RARE_SCOPED_4632",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p2"),
                ..Default::default()
            }
        )
        .is_empty()
    );
}

#[test]
fn trigram_and_bigram_exact_256_257_boundary_char_cap_and_restricted_scope() {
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
            &json!({ "projectId": "p1", "provider": "claude", "cwd": "/tmp/alpha" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s1");
    let (s2, _) = db
        .create_session(
            &json!({ "projectId": "p2", "provider": "claude", "cwd": "/tmp/beta" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create s2");

    let mut p1_tri_256 = Vec::new();
    let mut p1_kr_256 = Vec::new();
    for idx in 0..256usize {
        let sid = if idx % 2 == 0 { &s1.id } else { &s2.id };
        let text = format!("entry {idx} RESTOR_BOUND_256 경계값");
        let item = db
            .append_session_turn_message(
                sid,
                "messages",
                &json!({ "text": text }),
                TurnOrigin::Host,
            )
            .expect("append 256");
        let iid = item["itemId"].as_str().expect("itemId").to_string();
        if idx % 2 == 0 {
            p1_tri_256.push(iid.clone());
            p1_kr_256.push(iid);
        }
    }
    p1_tri_256.reverse();
    p1_kr_256.reverse();

    let collect_scoped = |q: &str,
                          scope: af_desk_db::TranscriptSearchScope<'_>,
                          allow_p1_only: bool|
     -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<i64> = None;
        for _ in 0..20 {
            let page_scope = af_desk_db::TranscriptSearchScope {
                project_id: scope.project_id,
                session_id: scope.session_id,
                role: scope.role,
                exclude_archived: scope.exclude_archived,
                restricted_scope: scope.restricted_scope,
            };
            let page = db
                .search_transcripts_scoped(q, page_scope, 25, cursor, |proj| {
                    !allow_p1_only || proj == Some("p1")
                })
                .expect("scoped search");
            for h in &page.hits {
                out.push(h.item_id.clone());
            }
            match page.next_cursor {
                Some(raw) => cursor = Some(raw.parse::<i64>().expect("cursor")),
                None => break,
            }
        }
        out
    };

    assert_eq!(
        collect_scoped(
            "RESTOR_BOUND_256",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            },
            false
        ),
        p1_tri_256
    );
    assert_eq!(
        collect_scoped(
            "경계값",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            },
            false
        ),
        p1_kr_256
    );
    assert_eq!(
        collect_scoped(
            "RESTOR_BOUND_256",
            af_desk_db::TranscriptSearchScope {
                restricted_scope: true,
                ..Default::default()
            },
            true
        ),
        p1_tri_256
    );

    let extra_257 = db
        .append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": "entry 257 RESTOR_BOUND_256 경계값" }),
            TurnOrigin::Host,
        )
        .expect("append 257");
    let id_257 = extra_257["itemId"].as_str().expect("id_257").to_string();
    let mut p1_tri_257 = vec![id_257.clone()];
    p1_tri_257.extend(p1_tri_256);
    let mut p1_kr_257 = vec![id_257];
    p1_kr_257.extend(p1_kr_256);

    assert_eq!(
        collect_scoped(
            "RESTOR_BOUND_256",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            },
            false
        ),
        p1_tri_257
    );
    assert_eq!(
        collect_scoped(
            "경계값",
            af_desk_db::TranscriptSearchScope {
                project_id: Some("p1"),
                ..Default::default()
            },
            false
        ),
        p1_kr_257
    );
    assert_eq!(
        collect_scoped(
            "RESTOR_BOUND_256",
            af_desk_db::TranscriptSearchScope {
                restricted_scope: true,
                ..Default::default()
            },
            true
        ),
        p1_tri_257
    );

    let big_body = "a".repeat(16_000);
    for idx in 0..25usize {
        db.append_session_turn_message(
            &s1.id,
            "messages",
            &json!({ "text": format!("BIGCAP_{idx} {big_body}") }),
            TurnOrigin::Host,
        )
        .expect("append big doc");
    }
    db.with_conn(|conn| {
        let max_rowid: i64 = conn.query_row("SELECT MAX(rowid) FROM items", [], |r| r.get(0))?;
        conn.execute_batch(
            "DELETE FROM item_search_bigram_fts; DELETE FROM item_search_trigram_fts;",
        )?;
        conn.execute(
            "UPDATE item_search_bigram_state SET unindexed_upper_rowid = ?1, target_rowid = ?1, done = 0 WHERE id = 1",
            [max_rowid],
        )?;
        Ok(())
    })
    .expect("reset for char cap backfill");
    let first = db
        .try_run_item_search_backfill_batch(250)
        .expect("backfill char cap batch")
        .expect("conn available");
    assert!(first.indexed_rows < 25, "char cap must split big docs");
    assert!(!first.done);
    let mut guard = 0usize;
    loop {
        guard += 1;
        let step = db
            .try_run_item_search_backfill_batch(250)
            .expect("continue char cap backfill")
            .expect("conn available");
        if step.done {
            break;
        }
        assert!(guard < 30);
    }
    let big_hit = db
        .search_transcripts("BIGCAP_0", Default::default(), 10, None)
        .expect("find earliest big doc after backfill");
    assert_eq!(big_hit.hits.len(), 1);
}
