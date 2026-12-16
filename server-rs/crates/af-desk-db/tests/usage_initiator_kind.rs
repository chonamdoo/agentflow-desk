use af_desk_db::migrate::DeskDb;
use af_desk_db::rusqlite::{Connection, params};
use af_desk_db::write_usage::{RecordTurnUsageInput, UsageInitiatorKind};
use af_protocol::policy::ElevationGrant;

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db")
}

fn usage_input(session_id: &str, turn_id: &str, kind: UsageInitiatorKind) -> RecordTurnUsageInput {
    RecordTurnUsageInput {
        session_id: session_id.to_string(),
        turn_id: turn_id.to_string(),
        thread_id: "th-1".to_string(),
        provider: "claude".to_string(),
        model: "claude-sonnet-5-5".to_string(),
        role: "agent".to_string(),
        source: "user".to_string(),
        input_tokens: 100,
        output_tokens: 10,
        ts: Some("2026-12-16T01:00:00Z".to_string()),
        initiator_kind: kind,
        ..Default::default()
    }
}

fn stored_kind(db: &DeskDb, session_id: &str, turn_id: &str) -> String {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT initiator_kind FROM usage_ledger WHERE session_id = ?1 AND turn_id = ?2",
            params![session_id, turn_id],
            |r| r.get::<_, String>(0),
        )?)
    })
    .expect("read initiator_kind")
}

fn seed_session(
    conn: &Connection,
    id: &str,
    started_by: &str,
    start_meta: Option<&str>,
    automation_run_id: Option<&str>,
) {
    conn.execute(
        "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, start_meta, automation_run_id)
         VALUES (?1, NULL, 'agent', ?2, 'p', ?1, 'write', 'claude', 'claude-sonnet-5-5', 'standard', 'idle', '/tmp', '2026-12-16T00:00:00Z', '2026-12-16T00:00:00Z', ?3, ?4)",
        params![id, started_by, start_meta, automation_run_id],
    )
    .expect("seed session");
}

#[test]
fn initiator_kind_values_are_closed_and_unknown_fails_closed() {
    let expected = [
        (UsageInitiatorKind::Owner, "owner"),
        (UsageInitiatorKind::OwnerRoutine, "owner_routine"),
        (UsageInitiatorKind::Automation, "automation"),
        (UsageInitiatorKind::Agent, "agent"),
        (UsageInitiatorKind::NonOwner, "non_owner"),
        (UsageInitiatorKind::Unknown, "unknown"),
    ];
    assert_eq!(UsageInitiatorKind::ALL.len(), expected.len());
    for (kind, raw) in expected {
        assert_eq!(kind.as_str(), raw);
        assert_eq!(UsageInitiatorKind::parse(raw), kind);
    }
    for raw in [
        "", " ", "OWNER", "user", "human", "guest", "owner ", "bogus",
    ] {
        let parsed = UsageInitiatorKind::parse(raw);
        if raw.trim() == "owner" {
            assert_eq!(parsed, UsageInitiatorKind::Owner, "{raw:?}");
        } else {
            assert_eq!(parsed, UsageInitiatorKind::Unknown, "{raw:?}");
        }
    }
    assert_eq!(
        RecordTurnUsageInput::default().initiator_kind,
        UsageInitiatorKind::Unknown
    );
    assert_eq!(
        UsageInitiatorKind::from_grant(ElevationGrant::Owner),
        UsageInitiatorKind::Owner
    );
    for grant in [
        ElevationGrant::MobileStandard,
        ElevationGrant::BotOrSessionToken,
        ElevationGrant::RequestBody,
    ] {
        assert_eq!(
            UsageInitiatorKind::from_grant(grant),
            UsageInitiatorKind::NonOwner,
            "{grant:?}"
        );
    }
    assert_eq!(
        UsageInitiatorKind::from_grant(ElevationGrant::Absent),
        UsageInitiatorKind::Unknown
    );
}

#[test]
fn record_turn_usage_stores_initiator_kind_and_never_overwrites_it() {
    let db = open_db();
    db.record_turn_usage(usage_input("s-1", "t-owner", UsageInitiatorKind::Owner))
        .expect("owner row");
    db.record_turn_usage(usage_input(
        "s-1",
        "t-default",
        UsageInitiatorKind::default(),
    ))
    .expect("default row");
    db.record_turn_usage(usage_input("s-1", "t-non", UsageInitiatorKind::NonOwner))
        .expect("non-owner row");
    assert_eq!(stored_kind(&db, "s-1", "t-owner"), "owner");
    assert_eq!(stored_kind(&db, "s-1", "t-default"), "unknown");
    assert_eq!(stored_kind(&db, "s-1", "t-non"), "non_owner");

    db.record_turn_usage(usage_input("s-1", "t-non", UsageInitiatorKind::Owner))
        .expect("rewrite non-owner as owner");
    db.record_turn_usage(usage_input("s-1", "t-default", UsageInitiatorKind::Owner))
        .expect("rewrite unknown as owner");
    db.record_turn_usage(usage_input("s-1", "t-owner", UsageInitiatorKind::NonOwner))
        .expect("rewrite owner as non-owner");
    assert_eq!(stored_kind(&db, "s-1", "t-non"), "non_owner");
    assert_eq!(stored_kind(&db, "s-1", "t-default"), "unknown");
    assert_eq!(stored_kind(&db, "s-1", "t-owner"), "owner");
}

#[test]
fn legacy_rows_without_the_column_read_as_unknown() {
    let db = open_db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, source, ts, updated_at)
             VALUES ('s-legacy', 't-1', 'th-1', 'claude', 'm', 'agent', 'user', '2026-12-16T01:00:00Z', '2026-12-16T01:00:00Z')",
            [],
        )?;
        conn.execute(
            "INSERT INTO usage_ledger (session_id, turn_id, thread_id, provider, model, role, source, ts, updated_at, initiator_kind)
             VALUES ('s-legacy', 't-2', 'th-1', 'claude', 'm', 'agent', 'user', '2026-12-16T01:00:00Z', '2026-12-16T01:00:00Z', 'channel_guest')",
            [],
        )?;
        Ok(())
    })
    .expect("seed legacy rows");
    assert_eq!(stored_kind(&db, "s-legacy", "t-1"), "unknown");

    let report = db
        .usage_report("2026-12-16", "2026-12-16", None)
        .expect("report");
    let keys: Vec<&str> = report
        .by_initiator_kind
        .iter()
        .map(|b| b.key.as_str())
        .collect();
    assert_eq!(keys, vec!["unknown"], "{keys:?}");
    assert_eq!(report.by_initiator_kind[0].totals.turns, 2);
}

#[test]
fn session_usage_attribution_classifies_each_start_path() {
    let db = open_db();
    db.with_conn(|conn| {
        seed_session(conn, "s-owner", r#"{"kind":"user"}"#, Some(r#"{"elevationGrant":"owner"}"#), None);
        seed_session(
            conn,
            "s-mobile",
            r#"{"kind":"user"}"#,
            Some(r#"{"elevationGrant":"mobile_standard"}"#),
            None,
        );
        seed_session(
            conn,
            "s-token",
            r#"{"kind":"user"}"#,
            Some(r#"{"elevationGrant":"bot_or_session_token"}"#),
            None,
        );
        seed_session(conn, "s-absent", r#"{"kind":"user"}"#, Some(r#"{"elevationGrant":"absent"}"#), None);
        seed_session(conn, "s-nometa", r#"{"kind":"user"}"#, None, None);
        seed_session(conn, "s-badmeta", r#"{"kind":"user"}"#, Some("not json"), None);
        seed_session(conn, "s-orch", r#"{"kind":"orchestrator"}"#, None, None);
        seed_session(conn, "s-pm", r#"{"kind":"pm"}"#, None, None);
        seed_session(conn, "s-bot", r#"{"kind":"automation","botId":"b1"}"#, None, None);
        seed_session(conn, "s-legacy-kind", "factory", None, None);
        seed_session(
            conn,
            "s-auto-run",
            r#"{"kind":"user"}"#,
            Some(r#"{"elevationGrant":"owner"}"#),
            Some("run-1"),
        );
        seed_session(
            conn,
            "s-auto-link",
            r#"{"kind":"user"}"#,
            Some(r#"{"elevationGrant":"owner"}"#),
            None,
        );
        conn.execute(
            "INSERT INTO automation_runs (id, automation_id, project_id, status, triggered_by, started_by, purpose, work_key, scope, session_id, started_at)
             VALUES ('run-1', 'auto-1', NULL, 'running', 'schedule', '{\"kind\":\"user\"}', 'p', 'w', 'write', 's-auto-run', '2026-12-16T00:00:00Z'),
                    ('run-2', 'auto-2', NULL, 'running', 'schedule', '{\"kind\":\"user\"}', 'p', 'w', 'write', 's-auto-link', '2026-12-16T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed sessions");

    for (sid, expected) in [
        ("s-owner", UsageInitiatorKind::Owner),
        ("s-mobile", UsageInitiatorKind::NonOwner),
        ("s-token", UsageInitiatorKind::NonOwner),
        ("s-absent", UsageInitiatorKind::Unknown),
        ("s-nometa", UsageInitiatorKind::Unknown),
        ("s-badmeta", UsageInitiatorKind::Unknown),
        ("s-orch", UsageInitiatorKind::Agent),
        ("s-pm", UsageInitiatorKind::Agent),
        ("s-bot", UsageInitiatorKind::Agent),
        ("s-legacy-kind", UsageInitiatorKind::Unknown),
        ("s-auto-run", UsageInitiatorKind::Automation),
        ("s-auto-link", UsageInitiatorKind::Automation),
    ] {
        let attr = db
            .session_usage_attribution(sid)
            .expect("attribution")
            .expect("session exists");
        assert_eq!(attr.initiator_kind, expected, "{sid}");
    }
}

#[test]
fn usage_report_groups_rows_by_initiator_kind_without_changing_totals() {
    let db = open_db();
    db.record_turn_usage(usage_input("s-a", "t-1", UsageInitiatorKind::Owner))
        .expect("owner 1");
    db.record_turn_usage(usage_input("s-a", "t-2", UsageInitiatorKind::Owner))
        .expect("owner 2");
    db.record_turn_usage(usage_input(
        "bot:b1",
        "t-1",
        UsageInitiatorKind::OwnerRoutine,
    ))
    .expect("routine");
    db.record_turn_usage(usage_input("s-b", "t-1", UsageInitiatorKind::NonOwner))
        .expect("non owner");
    db.record_turn_usage(usage_input("s-c", "t-1", UsageInitiatorKind::default()))
        .expect("unknown");

    let report = db
        .usage_report("2026-12-16", "2026-12-16", None)
        .expect("report");
    assert_eq!(report.totals.turns, 5);
    let turns_of = |key: &str| {
        report
            .by_initiator_kind
            .iter()
            .find(|b| b.key == key)
            .map(|b| b.totals.turns)
    };
    assert_eq!(turns_of("owner"), Some(2));
    assert_eq!(turns_of("owner_routine"), Some(1));
    assert_eq!(turns_of("non_owner"), Some(1));
    assert_eq!(turns_of("unknown"), Some(1));
    assert_eq!(turns_of("automation"), None);
    let bucket_turns: i64 = report
        .by_initiator_kind
        .iter()
        .map(|b| b.totals.turns)
        .sum();
    assert_eq!(bucket_turns, report.totals.turns);
}
