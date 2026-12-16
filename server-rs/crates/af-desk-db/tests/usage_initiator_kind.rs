use af_desk_db::migrate::DeskDb;
use af_desk_db::rusqlite::params;
use af_desk_db::write_sessions::SessionPolicyMetaPatch;
use af_desk_db::write_usage::{RecordTurnUsageInput, UsageInitiatorKind};
use af_protocol::policy::ElevationGrant;
use serde_json::{Value, json};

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

fn create(db: &DeskDb, id: &str, start_meta: Value, initiator: UsageInitiatorKind) {
    db.create_session(
        &json!({
            "id": id,
            "role": "agent",
            "startedBy": {"kind": "user"},
            "purpose": "p",
            "provider": "claude",
            "cwd": "/tmp",
            "startMeta": start_meta,
        }),
        initiator,
    )
    .expect("create session");
}

fn attributed(db: &DeskDb, sid: &str) -> UsageInitiatorKind {
    db.session_usage_attribution(sid)
        .expect("attribution")
        .expect("session exists")
        .initiator_kind
}

#[test]
fn session_start_precedence_is_requester_first() {
    let user = json!({"kind": "user"});
    let orch = json!({"kind": "orchestrator"});
    let bot = json!({"kind": "automation", "botId": "b1"});
    let cases = [
        (
            &user,
            Some(ElevationGrant::Owner),
            false,
            UsageInitiatorKind::Owner,
        ),
        (
            &user,
            Some(ElevationGrant::MobileStandard),
            false,
            UsageInitiatorKind::NonOwner,
        ),
        (
            &orch,
            Some(ElevationGrant::MobileStandard),
            false,
            UsageInitiatorKind::NonOwner,
        ),
        (
            &user,
            Some(ElevationGrant::BotOrSessionToken),
            false,
            UsageInitiatorKind::NonOwner,
        ),
        (
            &user,
            Some(ElevationGrant::RequestBody),
            false,
            UsageInitiatorKind::NonOwner,
        ),
        (
            &user,
            Some(ElevationGrant::Absent),
            false,
            UsageInitiatorKind::Unknown,
        ),
        (
            &orch,
            Some(ElevationGrant::Absent),
            false,
            UsageInitiatorKind::Unknown,
        ),
        (&user, None, false, UsageInitiatorKind::Unknown),
        (
            &orch,
            Some(ElevationGrant::Owner),
            false,
            UsageInitiatorKind::Agent,
        ),
        (&bot, None, false, UsageInitiatorKind::Agent),
        (
            &user,
            Some(ElevationGrant::MobileStandard),
            true,
            UsageInitiatorKind::Automation,
        ),
    ];
    for (started_by, grant, linked, expected) in cases {
        assert_eq!(
            UsageInitiatorKind::for_session_start(started_by, grant, linked),
            expected,
            "{started_by} {grant:?} {linked}"
        );
    }
}

#[test]
fn session_initiator_comes_from_the_argument_never_from_client_start_meta() {
    let db = open_db();
    create(
        &db,
        "s-forged",
        json!({"elevationGrant": "owner"}),
        UsageInitiatorKind::NonOwner,
    );
    create(&db, "s-owner", Value::Null, UsageInitiatorKind::Owner);
    create(
        &db,
        "s-auto",
        json!({"elevationGrant": "owner"}),
        UsageInitiatorKind::Automation,
    );
    create(
        &db,
        "s-unknown",
        json!({"elevationGrant": "owner"}),
        UsageInitiatorKind::Unknown,
    );
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, model, autonomy, status, cwd, created_at, updated_at, start_meta)
             VALUES ('s-legacy', NULL, 'agent', '{\"kind\":\"user\"}', 'p', 's-legacy', 'write', 'claude', 'claude-sonnet-5-5', 'standard', 'idle', '/tmp', '2026-12-16T00:00:00Z', '2026-12-16T00:00:00Z', '{\"elevationGrant\":\"owner\"}')",
            [],
        )?;
        Ok(())
    })
    .expect("seed legacy row");
    for (sid, expected) in [
        ("s-forged", UsageInitiatorKind::NonOwner),
        ("s-owner", UsageInitiatorKind::Owner),
        ("s-auto", UsageInitiatorKind::Automation),
        ("s-unknown", UsageInitiatorKind::Unknown),
        ("s-legacy", UsageInitiatorKind::Unknown),
    ] {
        assert_eq!(attributed(&db, sid), expected, "{sid}");
    }
}

#[test]
fn session_patch_never_rewrites_the_recorded_initiator() {
    let db = open_db();
    create(
        &db,
        "s-mobile",
        json!({"elevationGrant": "mobile_standard"}),
        UsageInitiatorKind::NonOwner,
    );
    create(
        &db,
        "s-owner",
        json!({"elevationGrant": "owner"}),
        UsageInitiatorKind::Owner,
    );
    let to_owner = SessionPolicyMetaPatch {
        elevation_grant: Some("owner".to_string()),
        blackbox: None,
    };
    db.update_session_with_policy_meta("s-mobile", &json!({"autonomy": "auto"}), Some(&to_owner))
        .expect("patch mobile session");
    let to_absent = SessionPolicyMetaPatch {
        elevation_grant: Some("absent".to_string()),
        blackbox: None,
    };
    db.update_session_with_policy_meta(
        "s-owner",
        &json!({"autonomy": "supervised"}),
        Some(&to_absent),
    )
    .expect("patch owner session");
    let meta = db.get_session("s-mobile").expect("session").start_meta;
    assert_eq!(
        meta.as_ref()
            .and_then(|m| m.get("elevationGrant"))
            .and_then(Value::as_str),
        Some("owner")
    );
    assert_eq!(attributed(&db, "s-mobile"), UsageInitiatorKind::NonOwner);
    assert_eq!(attributed(&db, "s-owner"), UsageInitiatorKind::Owner);
}

#[test]
fn role_triage_derived_fork_and_side_chat_sessions_record_the_given_initiator() {
    let db = open_db();
    create(
        &db,
        "s-root",
        json!({"elevationGrant": "owner"}),
        UsageInitiatorKind::Owner,
    );
    let (fork, _) = db
        .fork_session("s-root", &json!({}), UsageInitiatorKind::NonOwner)
        .expect("fork");
    let (side, _) = db
        .create_side_chat_session(
            "s-root",
            &json!({"question": "why"}),
            UsageInitiatorKind::Owner,
        )
        .expect("side chat");
    let (derived, _) = db
        .create_derived_session(
            &json!({
                "role": "agent",
                "startedBy": {"kind": "orchestrator"},
                "purpose": "p",
                "provider": "claude",
                "cwd": "/tmp",
                "startMeta": {"elevationGrant": "owner"},
            }),
            None,
            None,
            UsageInitiatorKind::NonOwner,
        )
        .expect("derived");
    let (orch, _) = db
        .ensure_role_session(
            "orchestrator",
            None,
            true,
            &json!({"provider": "claude", "cwd": "/tmp", "startMeta": {"elevationGrant": "owner"}}),
            UsageInitiatorKind::NonOwner,
        )
        .expect("orchestrator");
    assert_eq!(attributed(&db, &fork.id), UsageInitiatorKind::NonOwner);
    assert_eq!(attributed(&db, &side.id), UsageInitiatorKind::Owner);
    assert_eq!(attributed(&db, &derived.id), UsageInitiatorKind::NonOwner);
    assert_eq!(attributed(&db, &orch.id), UsageInitiatorKind::NonOwner);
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

#[test]
fn create_bot_run_uses_explicit_initiator_and_ignores_body_field() {
    use std::collections::HashSet;

    let db = open_db();
    let bot = db
        .create_bot(&json!({
            "displayName": "Initiator Run Bot",
            "role": "ops",
            "agentHarness": "codex"
        }))
        .expect("create bot");
    let bot_id = bot["botId"].as_str().expect("botId").to_string();
    for (rid, title) in [
        ("rt-forged", "Forged Queue"),
        ("rt-sched", "Scheduled Queue"),
        ("rt-legacy", "Legacy Queue"),
    ] {
        db.create_bot_routine(
            &bot_id,
            &json!({
                "routineId": rid,
                "title": title,
                "scheduleMode": "daily",
                "timeOfDay": "09:00",
                "overlapPolicy": "queue",
                "paused": false
            }),
        )
        .expect("create routine");
    }

    let forged = db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": format!("{bot_id}:rt-forged"),
                "prompt": "forged",
                "state": "QUEUED",
                "overlapPolicy": "queue",
                "initiatorKind": "owner"
            }),
            UsageInitiatorKind::NonOwner,
        )
        .expect("create forged queued run");
    let forged_id = forged["runId"].as_str().expect("forged runId").to_string();

    let scheduled = db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": format!("{bot_id}:rt-sched"),
                "prompt": "scheduled",
                "state": "QUEUED",
                "overlapPolicy": "queue",
                "initiatorKind": "non_owner"
            }),
            UsageInitiatorKind::OwnerRoutine,
        )
        .expect("create scheduled queued run");
    let sched_id = scheduled["runId"]
        .as_str()
        .expect("sched runId")
        .to_string();

    let legacy = db
        .create_bot_run(
            &bot_id,
            &json!({
                "domain": "custom",
                "routineId": format!("{bot_id}:rt-legacy"),
                "prompt": "legacy",
                "state": "QUEUED",
                "overlapPolicy": "queue"
            }),
            UsageInitiatorKind::Owner,
        )
        .expect("create legacy queued run");
    let legacy_id = legacy["runId"].as_str().expect("legacy runId").to_string();
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM desk_flags WHERE key = ?1",
            params![format!("routine_run_input:{legacy_id}")],
        )?;
        Ok(())
    })
    .expect("delete routine_run_input");

    let ready = db
        .list_ready_queued_routine_runs_excluding(&HashSet::new())
        .expect("list ready queued runs");
    let kind_for = |run_id: &str| {
        ready
            .iter()
            .find(|row| row["runId"].as_str() == Some(run_id))
            .and_then(|row| row["initiatorKind"].as_str())
    };
    assert_eq!(kind_for(&forged_id), Some("non_owner"), "{ready:?}");
    assert_eq!(kind_for(&sched_id), Some("owner_routine"), "{ready:?}");
    assert_eq!(kind_for(&legacy_id), Some("unknown"), "{ready:?}");
}
