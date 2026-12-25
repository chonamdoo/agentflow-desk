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

    let fts_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search_fts WHERE item_search_fts MATCH '\"G21\"'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("query item_search_fts row");
    assert_eq!(fts_count, 1);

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

    let comp_fts_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search_fts WHERE item_search_fts MATCH '\"G21\"'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("query assistant item_search_fts row");
    assert_eq!(comp_fts_count, 2);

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

    let started = db
        .start_queued_session_turn(
            &s1.id,
            t3["threadId"].as_str().expect("t3 threadId"),
            t3["turnId"].as_str().expect("t3 turnId"),
        )
        .expect("start queued turn 3");
    assert!(started);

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
fn hangul_trigram_fts_search_matches_independent_scan_with_cursors() {
    use af_desk_db::TranscriptSearchScope;

    fn strip_and_lower(input: &str) -> String {
        let mut out = String::new();
        for ch in input.chars() {
            for lower in ch.to_lowercase() {
                if matches!(
                    lower,
                    '\u{0300}'..='\u{036F}'
                        | '\u{1AB0}'..='\u{1AFF}'
                        | '\u{1DC0}'..='\u{1DFF}'
                        | '\u{20D0}'..='\u{20FF}'
                        | '\u{FE20}'..='\u{FE2F}'
                ) {
                    continue;
                }
                match lower {
                    'é' => out.push('e'),
                    _ => out.push(lower),
                }
            }
        }
        out
    }

    fn expected_hits(
        db: &DeskDb,
        query: &str,
        scope: &TranscriptSearchScope<'_>,
    ) -> Vec<(i64, String, String)> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(strip_and_lower)
            .filter(|t| !t.is_empty())
            .collect();
        db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT i.rowid, i.session_id, i.id, i.data, isrc.text,
                        s.archived_at, s.deleted_at, s.project_id, s.role
                 FROM items i
                 JOIN sessions s ON s.id = i.session_id
                 LEFT JOIN item_search isrc
                   ON isrc.session_id = i.session_id AND isrc.item_id = i.id
                 ORDER BY i.rowid DESC",
            )?;
            let rows = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, Option<String>>(4)?,
                    r.get::<_, Option<String>>(5)?,
                    r.get::<_, Option<String>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, String>(8)?,
                ))
            })?;
            let mut out = Vec::new();
            for row in rows {
                let (rowid, sid, iid, data, indexed, archived, deleted, project, role) = row?;
                if deleted.is_some() {
                    continue;
                }
                if !matches!(role.trim(), "orchestrator" | "pm" | "agent" | "worker") {
                    continue;
                }
                if scope.exclude_archived && archived.is_some() {
                    continue;
                }
                if let Some(pid) = scope.project_id
                    && project.as_deref() != Some(pid)
                {
                    continue;
                }
                if let Some(filter_sid) = scope.session_id
                    && sid != filter_sid
                {
                    continue;
                }
                if let Some(filter_role) = scope.role
                    && role != filter_role
                {
                    continue;
                }
                let text = match indexed {
                    Some(t) => t,
                    None => serde_json::from_str::<serde_json::Value>(&data)
                        .ok()
                        .and_then(|v| {
                            v.get("input")
                                .and_then(|i| i.get("text"))
                                .and_then(serde_json::Value::as_str)
                                .map(str::to_owned)
                        })
                        .unwrap_or_default(),
                };
                let folded = strip_and_lower(&text);
                if !terms.is_empty() && terms.iter().all(|term| folded.contains(term)) {
                    out.push((rowid, sid, iid));
                }
            }
            Ok(out)
        })
        .expect("compute independent expected hits")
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

    let make_session = |project: &str| {
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": project,
                    "provider": "claude",
                    "cwd": "/tmp"
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?1, '2026-12-01T00:00:00Z')",
                [&sess.id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES (?1, 't1', ?1, 'completed', '2026-12-01T00:00:00Z')",
                [&sess.id],
            )?;
            Ok(())
        })
        .expect("seed thread and turn");
        sess.id
    };

    let s1 = make_session("p1");
    let s2_archived = make_session("p1");
    let s3_deleted = make_session("p1");
    let s4_other_proj = make_session("p2");
    let filler_session = make_session("p1");

    let insert_item = |conn: &rusqlite::Connection,
                       sid: &str,
                       iid: &str,
                       pos: i64,
                       text: &str,
                       index_mode: Option<i64>|
     -> rusqlite::Result<i64> {
        let data = json!({
            "id": iid,
            "kind": "user_message",
            "input": { "text": text }
        })
        .to_string();
        conn.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
             VALUES (?1, ?2, ?1, 't1', ?3, 'user_message', 'completed', ?4, '2026-12-01T00:00:01Z', '2026-12-01T00:00:01Z')",
            rusqlite::params![sid, iid, pos, data],
        )?;
        let rowid = conn.last_insert_rowid();
        if let Some(custom_id) = index_mode {
            let search_id = if custom_id < 0 { rowid } else { custom_id };
            conn.execute(
                "INSERT INTO item_search (id, session_id, item_id, text) VALUES (?1, ?2, ?3, ?4)",
                rusqlite::params![search_id, sid, iid, text],
            )?;
        }
        Ok(rowid)
    };

    db.with_conn(|conn| {
        let mut pos = 0i64;
        let mut next_pos = || {
            pos += 1;
            pos
        };
        let first_rowid = insert_item(
            conn,
            &s1,
            "old-unindexed",
            next_pos(),
            "가나다라 일반 미색인 행 api",
            None,
        )?;
        assert_eq!(first_rowid, 1);

        insert_item(
            conn,
            &s1,
            "old-indexed-plain",
            next_pos(),
            "가나다라 색인 평문 api",
            Some(-1),
        )?;
        let high_rowid = insert_item(
            conn,
            &s1,
            "old-mismatch-high",
            next_pos(),
            "가나다라 큰아이디 색인 API",
            Some(50_000),
        )?;
        assert!(high_rowid < 50_000);

        let low_rowid = insert_item(
            conn,
            &s1,
            "old-mismatch-low",
            next_pos(),
            "가나다라 작은아이디 색인 api",
            Some(1),
        )?;
        assert!(low_rowid > 1);

        for (iid, text) in [
            ("old-mark-ab", "가\u{0305}나다 색인"),
            ("old-mark-bc-mid", "가나\u{0305}다라 색인"),
            ("old-mark-bc-end", "가나\u{0305}다"),
            ("old-mark-double-ab", "가\u{0305}\u{030D}나다 색인"),
            ("old-mark-double-bc-end", "가나\u{0305}\u{030D}다"),
            ("old-mark-removed-bc-end", "가나\u{0301}다"),
            ("old-ypogegrammeni-ab", "가\u{0345}나다 색인"),
            ("old-ypogegrammeni-bc-end", "가나\u{0345}다"),
            ("old-ypogegrammeni-bc-mid", "가나\u{0345}다라 색인"),
            ("old-ypogegrammeni-double-bc-end", "가나\u{0345}\u{0345}다"),
            ("old-ypogegrammeni-plus-mark-bc", "가나\u{0345}\u{0305}다"),
            ("old-punct-ops", "\"가나다라\"* AND NEAR - : Café"),
            ("old-short-symbols", "가나 100% foo_bar"),
            ("old-upper-mixed", "가나다라 API 검색 테스트"),
        ] {
            insert_item(conn, &s1, iid, next_pos(), text, Some(-1))?;
        }

        insert_item(
            conn,
            &s2_archived,
            "archived-hit",
            next_pos(),
            "가나다라 보관 대화 api",
            Some(-1),
        )?;
        insert_item(
            conn,
            &s3_deleted,
            "deleted-hit",
            next_pos(),
            "가나다라 삭제 대화 api",
            Some(-1),
        )?;
        insert_item(
            conn,
            &s4_other_proj,
            "other-proj-hit",
            next_pos(),
            "가나다라 다른 프로젝트 api",
            Some(-1),
        )?;

        conn.execute_batch("BEGIN")?;
        for idx in 0..2700 {
            let iid = format!("filler-{idx}");
            let text = format!("zzq {idx}");
            insert_item(conn, &filler_session, &iid, next_pos(), &text, Some(-1))?;
        }
        conn.execute_batch("COMMIT")?;

        insert_item(
            conn,
            &s1,
            "new-indexed",
            next_pos(),
            "가나다라 최신 색인 api",
            Some(-1),
        )?;
        insert_item(
            conn,
            &s1,
            "new-unindexed",
            next_pos(),
            "가나다라 최신 미색인 api",
            None,
        )?;

        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
            [&s2_archived],
        )?;
        conn.execute(
            "UPDATE sessions SET deleted_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
            [&s3_deleted],
        )?;
        Ok(())
    })
    .expect("seed mixed dataset");

    let queries = [
        "가나다",
        "가나다라",
        "가나다라 api",
        "API",
        "cafe",
        "\"가나다라\"*",
        "가나다라 AND NEAR - :",
        "가나",
        "foo_bar",
        "100%",
        "존재하지않는한글검색어",
        "\"unterminated",
        "가\u{0305}나다",
    ];
    let scopes: [(Option<&str>, Option<&str>, bool); 4] = [
        (None, None, false),
        (None, None, true),
        (Some("p1"), None, true),
        (None, Some(s1.as_str()), true),
    ];

    for (project_id, session_id, exclude_archived) in scopes {
        for (query, page_limit) in queries.iter().flat_map(|q| [(*q, 2usize), (*q, 25)]) {
            let expected_scope = TranscriptSearchScope {
                project_id,
                session_id,
                exclude_archived,
                ..Default::default()
            };
            let expected = expected_hits(&db, query, &expected_scope);
            let mut cursor: Option<i64> = None;
            let mut offset = 0usize;
            let mut iterations = 0usize;
            loop {
                iterations += 1;
                assert!(iterations <= 50, "pagination loop for `{query}`");
                let page = db
                    .search_transcripts(
                        query,
                        TranscriptSearchScope {
                            project_id,
                            session_id,
                            exclude_archived,
                            ..Default::default()
                        },
                        page_limit,
                        cursor,
                    )
                    .expect("search page");
                let end = (offset + page_limit).min(expected.len());
                let slice = &expected[offset..end];
                let got_pairs: Vec<(&str, &str)> = page
                    .hits
                    .iter()
                    .map(|h| (h.session_id.as_str(), h.item_id.as_str()))
                    .collect();
                let exp_pairs: Vec<(&str, &str)> = slice
                    .iter()
                    .map(|(_, sid, iid)| (sid.as_str(), iid.as_str()))
                    .collect();
                assert_eq!(
                    got_pairs, exp_pairs,
                    "hits mismatch for query `{query}` at offset {offset}"
                );
                let exp_cursor = if end < expected.len() {
                    slice.last().map(|(rowid, _, _)| rowid.to_string())
                } else {
                    None
                };
                assert_eq!(
                    page.next_cursor, exp_cursor,
                    "cursor mismatch for query `{query}` at offset {offset}"
                );
                match page.next_cursor {
                    Some(raw) => {
                        let parsed = raw.parse::<i64>().expect("numeric cursor");
                        if let Some(prev) = cursor {
                            assert!(parsed < prev, "cursor must decrease for `{query}`");
                        }
                        cursor = Some(parsed);
                        offset = end;
                    }
                    None => break,
                }
            }
        }
    }
}

#[test]
fn hangul_trigram_fts_search_respects_project_visible_and_deleted_sessions_with_unindexed_rows() {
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

    let make_session = |project: &str| {
        let (sess, _) = db
            .create_session(
                &json!({
                    "projectId": project,
                    "provider": "claude",
                    "cwd": "/tmp"
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
            .expect("create session");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO threads (session_id, id, created_at) VALUES (?1, ?1, '2026-12-01T00:00:00Z')",
                [&sess.id],
            )?;
            conn.execute(
                "INSERT INTO turns (session_id, id, thread_id, status, started_at)
                 VALUES (?1, 't1', ?1, 'completed', '2026-12-01T00:00:00Z')",
                [&sess.id],
            )?;
            Ok(())
        })
        .expect("seed thread and turn");
        sess.id
    };

    let s1 = make_session("p1");
    let s2 = make_session("p2");
    let s3_deleted = make_session("p1");

    db.with_conn(|conn| {
        let insert =
            |sid: &str, iid: &str, pos: i64, text: &str, indexed: bool| -> rusqlite::Result<()> {
                let data = json!({
                    "id": iid,
                    "kind": "user_message",
                    "input": { "text": text }
                })
                .to_string();
                conn.execute(
                    "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at)
                     VALUES (?1, ?2, ?1, 't1', ?3, 'user_message', 'completed', ?4, '2026-12-01T00:00:01Z', '2026-12-01T00:00:01Z')",
                    rusqlite::params![sid, iid, pos, data],
                )?;
                let rowid = conn.last_insert_rowid();
                if indexed {
                    conn.execute(
                        "INSERT INTO item_search (id, session_id, item_id, text) VALUES (?1, ?2, ?3, ?4)",
                        rusqlite::params![rowid, sid, iid, text],
                    )?;
                }
                Ok(())
            };

        insert(&s1, "p1-unindexed", 1, "한글색인누락 옛행입니다", false)?;
        insert(&s1, "p1-indexed", 2, "한글색인누락 정상색인", true)?;
        insert(&s2, "p2-indexed", 1, "한글색인누락 다른프로젝트", true)?;
        insert(
            &s3_deleted,
            "p1-deleted-indexed",
            1,
            "한글색인누락 삭제된대화",
            true,
        )?;

        conn.execute_batch("BEGIN")?;
        for idx in 0..560 {
            insert(
                &s1,
                &format!("filler-{idx}"),
                10 + idx,
                &format!("zzq {idx}"),
                true,
            )?;
        }
        conn.execute_batch("COMMIT")?;

        conn.execute(
            "UPDATE sessions SET deleted_at = '2026-12-02T00:00:00Z' WHERE id = ?1",
            [&s3_deleted],
        )?;
        Ok(())
    })
    .expect("seed visibility test rows");

    let still_in_fts: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM item_search_fts WHERE item_search_fts MATCH '\"삭제된\"'",
                [],
                |r| r.get(0),
            )?)
        })
        .expect("check deleted row remains in fts");
    assert_eq!(still_in_fts, 1);

    let res = db
        .search_transcripts_scoped("한글색인누락", Default::default(), 20, None, |pid| {
            pid == Some("p1")
        })
        .expect("scoped hangul search");
    let ids: Vec<(&str, &str)> = res
        .hits
        .iter()
        .map(|h| (h.session_id.as_str(), h.item_id.as_str()))
        .collect();
    assert_eq!(
        ids,
        vec![(s1.as_str(), "p1-indexed"), (s1.as_str(), "p1-unindexed")]
    );
    assert!(res.next_cursor.is_none());
}
