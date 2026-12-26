use af_desk_db::migrate::DeskDb;
use af_desk_db::pm_swarm::*;
use af_desk_db_core::DbError;

fn open_memory() -> DeskDb {
    DeskDb::open_in_memory(None).expect("open in-memory db")
}

fn code_of(err: &DbError) -> &'static str {
    match err {
        DbError::Conflict { code, .. }
        | DbError::NotFound { code, .. }
        | DbError::InvalidInput { code, .. }
        | DbError::Forbidden { code, .. } => code,
        other => panic!("unexpected error: {other:?}"),
    }
}

fn make_plan_slice(
    slice_id: &str,
    plan_id: &str,
    plan_sha: &str,
    request_id: &str,
    epoch: i64,
) -> NewPmSwarmSlice {
    NewPmSwarmSlice {
        slice_id: slice_id.to_string(),
        project_id: "proj-a".to_string(),
        mode: SliceMode::Plan,
        provenance: SliceProvenance::User,
        declared_owned_paths_json: "[\"src/a.rs\"]".to_string(),
        plan_id: Some(plan_id.to_string()),
        plan_sha: Some(plan_sha.to_string()),
        authorized_estop_epoch: epoch,
        request_id: request_id.to_string(),
        pinned_provider: "claude".to_string(),
        pinned_model: "model-x".to_string(),
        pinned_effort: Some("high".to_string()),
    }
}

#[test]
fn pm_plan_consumption_without_approval_is_refused() {
    let db = open_memory();
    db.create_pm_plan("proj-a", "plan-1", "sha-1", "{}")
        .expect("create plan");

    let err = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-1")),
    )
    .expect_err("unapproved plan must be refused");
    assert_eq!(code_of(&err), "plan_not_approved");

    let wrong_project = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-b", "plan-1", "sha-1")),
    )
    .expect_err("wrong project must be refused");
    assert_eq!(code_of(&wrong_project), "plan_not_found");

    let wrong_sha = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-other")),
    )
    .expect_err("wrong sha must be refused");
    assert_eq!(code_of(&wrong_sha), "plan_sha_mismatch");

    let partial = finish(db.with_write_tx(|conn| {
        conn.execute(
            "UPDATE pm_swarm_notes SET approved_at = '2026-12-01T00:00:00Z', \
             approved_estop_epoch = NULL WHERE plan_id = 'plan-1'",
            [],
        )?;
        consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-1")
    }))
    .expect_err("missing approved_estop_epoch must be refused");
    assert_eq!(code_of(&partial), "plan_not_approved");

    let consumed = finish(db.with_write_tx(|conn| {
        approve_pm_plan(conn, "proj-a", "plan-1", "sha-1")?;
        consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-1")
    }))
    .expect("approve then consume");
    assert!(consumed.approved_at.is_some());
    assert!(consumed.consumed_at.is_some());
}

#[test]
fn plan_revision_clears_approval_and_epoch_change_invalidates_it() {
    let db = open_memory();
    db.create_pm_plan("proj-a", "plan-1", "sha-1", "{}")
        .unwrap();
    let err = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-1")),
    )
    .expect_err("not approved");
    assert_eq!(code_of(&err), "plan_not_approved");
    let err = db
        .with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-1", "bad"))
        .expect_err("sha");
    assert_eq!(code_of(&err), "plan_sha_mismatch");

    let approved = db
        .with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-1", "sha-1"))
        .unwrap();
    assert!(approved.approved_at.is_some());
    let revised = db.revise_pm_plan("plan-1", "sha-2", "{\"v\":2}").unwrap();
    assert_eq!(revised.plan_sha, "sha-2");
    assert!(revised.approved_at.is_none());
    assert!(revised.approved_estop_epoch.is_none());
    let err = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-2")),
    )
    .expect_err("approval cleared");
    assert_eq!(code_of(&err), "plan_not_approved");

    db.set_estop(true).unwrap();
    let err = db
        .with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-1", "sha-2"))
        .expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    db.set_estop(false).unwrap();

    db.with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-1", "sha-2"))
        .unwrap();
    db.set_estop(true).unwrap();
    let err = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-2")),
    )
    .expect_err("estop");
    assert_eq!(code_of(&err), "estop_active");
    assert!(
        db.get_pm_plan("plan-1")
            .unwrap()
            .unwrap()
            .approved_at
            .is_some()
    );
    db.set_estop(false).unwrap();
    let err = finish(
        db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-2")),
    )
    .expect_err("epoch changed");
    assert_eq!(code_of(&err), "estop_epoch_changed");
    assert!(
        db.get_pm_plan("plan-1")
            .unwrap()
            .unwrap()
            .approved_at
            .is_none()
    );

    db.with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-1", "sha-2"))
        .unwrap();
    finish(db.with_write_tx(|conn| consume_pm_plan_approval(conn, "proj-a", "plan-1", "sha-2")))
        .unwrap();
    let err = db
        .revise_pm_plan("plan-1", "sha-3", "{}")
        .expect_err("consumed");
    assert_eq!(code_of(&err), "plan_already_consumed");
    let err = db
        .with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "missing", "x"))
        .expect_err("missing");
    assert_eq!(code_of(&err), "plan_not_found");
}

#[test]
fn pm_plan_revision_invalidates_previous_approval() {
    let db = open_memory();
    db.create_pm_plan_with_scoped_slices(
        "proj-a",
        "plan-same",
        "sha-same",
        "{\"v\":1}",
        vec![
            make_plan_slice("s1", "plan-same", "sha-same", "plan-same:attempt-0:a", 0),
            make_plan_slice("s2", "plan-same", "sha-same", "plan-same:attempt-0:b", 0),
        ],
    )
    .expect("create plan");

    let approved = db
        .with_write_tx(|conn| approve_pm_plan(conn, "proj-a", "plan-same", "sha-same"))
        .expect("approve");
    assert!(approved.approved_at.is_some());
    assert!(approved.approved_estop_epoch.is_some());

    let (revised, slices) = db
        .revise_pm_plan_with_scoped_slices(
            "proj-a",
            "plan-same",
            Some("sha-same"),
            "sha-same",
            "{\"v\":1}",
            vec![
                make_plan_slice("s3", "plan-same", "sha-same", "plan-same:attempt-0:a", 0),
                make_plan_slice("s4", "plan-same", "sha-same", "plan-same:attempt-0:b", 0),
            ],
        )
        .expect("revise with identical sha");
    assert_eq!(revised.plan_sha, "sha-same");
    assert!(revised.approved_at.is_none());
    assert!(revised.approved_estop_epoch.is_none());
    assert_eq!(slices.len(), 2);
    assert!(slices.iter().all(|s| s.state == SliceState::Scoped));

    let err =
        finish(db.with_write_tx(|conn| {
            consume_pm_plan_approval(conn, "proj-a", "plan-same", "sha-same")
        }))
        .expect_err("previous approval must be cleared even with same sha");
    assert_eq!(code_of(&err), "plan_not_approved");
}

#[test]
fn pm_swarm_pinned_provider_accepts_valid_slugs_and_rejects_malformed_ids() {
    let db = open_memory();
    for (idx, provider) in ["claude", "codex", "agy", "acme-coder", "provider-4"]
        .into_iter()
        .enumerate()
    {
        let mut input = make_plan_slice(
            &format!("slice-p-{idx}"),
            "plan-p",
            "sha-p",
            &format!("req-p-{idx}"),
            0,
        );
        input.pinned_provider = provider.to_string();
        let created = db
            .create_pm_swarm_slice(input)
            .unwrap_or_else(|err| panic!("expected {provider} accepted: {err:?}"));
        assert_eq!(created.pinned_provider, provider);
    }

    let too_long = "a".repeat(64);
    for bad in [
        "",
        " ",
        "../evil",
        "CLAUDE",
        "bad_id",
        "-leading",
        "has space",
        "bad\0id",
        too_long.as_str(),
    ] {
        let mut input = make_plan_slice("slice-bad", "plan-bad", "sha-bad", "req-bad", 0);
        input.pinned_provider = bad.to_string();
        let err = db
            .create_pm_swarm_slice(input)
            .expect_err("malformed provider must fail");
        assert_eq!(code_of(&err), "invalid_pinned_provider", "{bad:?}");
        let sql_err = db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO pm_swarm_slices (slice_id, project_id, mode, state, provenance, \
                 declared_owned_paths_json, authorized_estop_epoch, start_attempted, request_id, \
                 pinned_provider, pinned_model, created_at, updated_at) \
                 VALUES ('raw-bad', 'proj-a', 'single', 'draft', 'user', '[]', 0, 0, 'raw-req', ?1, 'm', 't', 't')",
                [bad],
            )?;
            Ok(())
        });
        assert!(sql_err.is_err(), "SQLite CHECK must reject {bad:?}");
    }
}
