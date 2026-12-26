use super::*;

fn fixture() -> State {
    let mut s = State::default();
    s.config.enabled = true;
    s.config.providers = vec![Provider(ProviderId::Claude)];
    s.signals.skill = digest(&"v1");
    s.signals
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    s
}

fn rows(i: usize) -> Value {
    let mut rows = vec![];
    for t in ["simple", "complex"] {
        for a in ["pre", "post"] {
            rows.push(
                json!({"provider":"claude","model":"test-1","task":t,"arm":a,
                "passed":true,"tokens":if a=="pre"{50}else{100},"elapsedMs":200,
                "runId":format!("trial-{i}-{t}-{a}"),"delivered":true,"completed":true,
                "inputHash":format!("{:x}{}",i%16,&digest(&(i,t))[1..]),
                "graderHash":digest(&t),"evidenceHash":digest(&(i,t,a))}),
            );
        }
    }
    json!(rows)
}

fn batch(s: &State, rows: Value) -> Batch {
    Batch::new(s.signals.binding(), serde_json::from_value(rows).unwrap())
}

fn scores(s: &State) -> Value {
    let skill = s.signals.binding();
    let cli = s.signals.cli_binding(s.cli_epoch);
    json!(score::evaluate(
        &s.config.providers,
        &s.signals.models,
        &s.batches,
        Bindings {
            skill: &skill,
            cli: &cli,
            qa: s.signals.qa.as_deref(),
        }
    ))
}

fn result(s: &State) -> Value {
    scores(s)[0].clone()
}

#[test]
fn training_cannot_overrule_holdout_or_missing_usage() {
    let mut s = fixture();
    for i in 0..15 {
        s.batches.push(batch(&s, rows(i)));
    }
    assert_eq!(result(&s)["decision"], "insufficient");
    s.batches.push(batch(&s, rows(15)));
    assert_eq!(result(&s)["reducedTasks"], json!(["simple", "complex"]));
    assert_eq!(result(&s)["rounds"], 2);
    assert_eq!(result(&s)["before"]["tokens"], 1600);
    let mut v = rows(0);
    v[0]["elapsedMs"] = json!(201);
    s.batches[0] = batch(&s, v.clone());
    assert_eq!(result(&s)["reducedTasks"], json!(["complex"]));
    v[2]["tokens"] = json!(100);
    s.batches[0] = batch(&s, v.clone());
    assert_eq!(result(&s)["decision"], "keep");
    v[0]["passed"] = json!(false);
    s.batches[0] = batch(&s, v.clone());
    assert_eq!(result(&s)["decision"], "regression");
    v[1]["tokens"] = Value::Null;
    s.batches[0] = batch(&s, v.clone());
    assert_eq!(result(&s)["decision"], "insufficient");
    assert_eq!(result(&s)["after"]["tokens"], Value::Null);
    v[0]["completed"] = json!(false);
    s.batches[0] = batch(&s, v);
    assert_eq!(result(&s)["before"], Value::Null);
}

#[test]
fn repeats_and_unidentified_models_cannot_qualify() {
    for model in ["default", "N/A", "unknown-model", "test-1"] {
        let mut s = fixture();
        for i in 0..16 {
            let mut v = rows(i);
            for r in v.as_array_mut().unwrap() {
                r["model"] = json!(model);
                if model == "test-1" {
                    r["inputHash"] = digest(&(i % 2, &r["task"])).into();
                }
            }
            s.batches.push(batch(&s, v));
        }
        let scores = scores(&s);
        let actual = scores
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["model"] == model)
            .unwrap();
        assert_eq!(actual["decision"], "insufficient");
        assert_eq!(actual["pairs"], 32);
    }
}

#[test]
fn rejects_mixed_actions_and_malformed_evidence() {
    assert!(
        serde_json::from_value::<Request>(json!({"action":"approve","revision":0,"liveLlm":true}))
            .is_err()
    );
    let s = fixture();
    assert!(!batch(&s, json!([])).valid(&s.config, &[], None));
    for (field, bad) in [
        ("runId", json!(" ")),
        ("graderHash", json!(digest(&9))),
        ("inputHash", json!(digest(&9))),
        ("provider", json!("agy")),
        ("arm", json!("post")),
        ("elapsedMs", json!(0)),
        ("model", json!("other")),
    ] {
        let mut v = rows(0);
        v[0][field] = bad;
        assert!(!batch(&s, v).valid(&s.config, &[], None), "{field}");
    }
    assert!(!batch(&s, rows(0)).valid(&s.config, &[batch(&s, rows(0))], None));
}

#[test]
fn approval_binds_project_revision_budget_and_environment() {
    let mut s = fixture();
    s.config.monthly_limit = 1;
    let now = Utc::now();
    s.refresh(now);
    s.apply("p", Action::Approve {}, now).unwrap();
    let id = s.plan.as_ref().unwrap().id.clone();
    let import = || Action::Import {
        plan_id: id.clone(),
        rows: serde_json::from_value(rows(1)).unwrap(),
    };
    assert_eq!(s.apply("q", import(), now), Err("stale_plan"));
    assert_eq!(
        s.apply("p", import(), now + chrono::Duration::hours(24)),
        Err("stale_plan")
    );
    s.apply("p", import(), now).unwrap();
    assert_eq!(s.apply("p", import(), now), Err("plan_required"));
    assert_eq!(s.apply("p", Action::Approve {}, now), Err("monthly_limit"));
    assert_eq!(s.apply("p", Action::Evaluate {}, now), Err("monthly_limit"));
    s.refresh(now + chrono::Duration::days(32));
    s.apply("p", Action::Approve {}, now).unwrap();
    let mut changed = s.signals.clone();
    changed
        .cli
        .insert(Provider(ProviderId::Claude), "v2".into());
    s.observe(changed);
    assert!(s.plan.is_none());
    assert_eq!(result(&s)["decision"], "unmeasured");
    assert!(matches!(s.pending, Some(Reason::Cli)));
}

#[test]
fn scheduler_coalesces_signals_and_fails_closed_on_corruption() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"path":dir,"name":"QA"}))
        .unwrap()
        .0
        .id;
    let read = || evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false);
    let save = |revision, config| {
        evaluation_store::access(
            &dir,
            &db,
            &pid,
            Signals::default(),
            Some(Request {
                revision,
                action: Action::Save { config },
            }),
            false,
        )
    };
    assert_eq!(read().unwrap()["revision"], 0);
    save(0, fixture().config).unwrap();
    evaluation_store::tick(&dir, &db, Signals::default());
    assert_eq!(read().unwrap()["used"], 1);
    let mut next = Signals::default();
    next.models
        .insert(Provider(ProviderId::Claude), vec!["new".into()]);
    evaluation_store::tick(&dir, &db, next.clone());
    evaluation_store::tick(&dir, &db, next.clone());
    let state = read().unwrap();
    assert_eq!(state["used"], 2);
    assert_eq!(state["history"][0]["reason"], "model");
    assert_eq!(state["history"][0]["results"][0]["model"], "new");
    db.create_session(
        &json!({"projectId":pid,"title":"Busy","provider":"claude"}),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .unwrap();
    next.cli
        .insert(Provider(ProviderId::Claude), "changed".into());
    evaluation_store::tick(&dir, &db, next.clone());
    assert_eq!(read().unwrap()["pending"], true);
    assert_eq!(read().unwrap()["used"], 2);
    save(4, Config::default()).unwrap();
    evaluation_store::tick(&dir, &db, next);
    assert_eq!(read().unwrap()["pending"], false);
    let path = dir
        .join(evaluation_store::ROOT)
        .join(format!("{}.json", digest(&pid)));
    let mut invalid: Value = serde_json::from_slice(&std::fs::read(&path).unwrap()).unwrap();
    invalid["state"]["used"] = json!(0);
    std::fs::write(path, invalid.to_string()).unwrap();
    assert_eq!(read(), Err("storage_error"));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn failure_requires_two_consecutive_failed_turns_from_the_same_provider() {
    use af_desk_db::write_sessions::TurnOrigin;
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Failure","path":dir}))
        .unwrap()
        .0
        .id;
    let sid = db
        .create_session(
            &json!({"projectId":pid,"title":"Trial","provider":"claude"}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap()
        .0
        .id;
    let fail = || {
        let t = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({"text":"task"}),
                TurnOrigin::Host,
            )
            .unwrap();
        db.fail_session_turn(
            &sid,
            t["threadId"].as_str().unwrap(),
            t["turnId"].as_str().unwrap(),
            "turn_timeout",
            "timeout",
            None,
        )
        .unwrap();
    };
    let observe = || evaluation_store::repeated(&db, &pid, Provider(ProviderId::Claude)).unwrap();
    fail();
    assert_eq!(observe(), None);
    fail();
    let key = observe().unwrap();
    assert_eq!(observe(), Some(key));
    assert_eq!(
        evaluation_store::repeated(&db, &pid, Provider(ProviderId::Agy)).unwrap(),
        None
    );
    db.append_session_turn_message(&sid, "messages", &json!({"text":"retry"}), TurnOrigin::Host)
        .unwrap();
    assert_eq!(observe(), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn user_confirmed_failures_trigger_evaluation_monotonically_without_false_retriggers() {
    use af_desk_db::write_sessions::TurnOrigin;
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Confirmed","path":dir}))
        .unwrap()
        .0
        .id;
    let sid = db
        .create_session(
            &json!({"projectId":pid,"title":"CompletedTurn","provider":"claude"}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap()
        .0
        .id;
    let completed = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({"text":"normal task"}),
            TurnOrigin::Host,
        )
        .unwrap();
    db.complete_session_turn(
        &sid,
        completed["threadId"].as_str().unwrap(),
        completed["turnId"].as_str().unwrap(),
        "looks finished",
        None,
        None,
    )
    .unwrap();
    let observe =
        || evaluation_store::confirmed_failures(&db, &pid, Provider(ProviderId::Claude)).unwrap();
    assert!(observe().is_empty());

    db.record_impossible_task(
        &pid,
        "imp-unclear",
        Some("dedup-unclear"),
        &json!({
            "asked": "ambiguous prompt",
            "wentWrong": "needed clarification",
            "reasonCategory": "unclear_request",
            "failedProvider": "claude",
            "sourceSessionId": sid,
            "provenance": "client",
        }),
    )
    .unwrap();
    db.record_impossible_task(
        &pid,
        "imp-review-cap",
        Some("dedup-review-cap"),
        &json!({
            "asked": "auto review cap",
            "wentWrong": "round cap hit",
            "reasonCategory": "verification_gap",
            "failedProvider": "claude",
            "authorId": "system:review_cap",
            "provenance": "client",
        }),
    )
    .unwrap();
    assert!(observe().is_empty());

    db.record_impossible_task(
        &pid,
        "imp-draft",
        Some("dedup-draft"),
        &json!({
            "asked": "unconfirmed draft",
            "wentWrong": "model limit",
            "reasonCategory": "real_model_limit",
            "failedProvider": "claude",
            "provenance": "client",
        }),
    )
    .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE self_improvement_proposals SET status = 'draft' WHERE project_id = ?1 AND id = 'imp-draft'",
            [&pid],
        )?;
        Ok(())
    })
    .unwrap();
    assert!(observe().is_empty());

    db.record_impossible_task(
        &pid,
        "imp-gap-1",
        Some("dedup-gap-1"),
        &json!({
            "asked": "secret raw prompt",
            "wentWrong": "missed edge case after normal exit",
            "reasonCategory": "verification_gap",
            "sourceSessionId": sid,
            "provenance": "client",
        }),
    )
    .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = '2026-12-26T00:00:00Z' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })
    .unwrap();
    let active_after_archive = observe();
    assert_eq!(active_after_archive.get("imp-gap-1"), Some(&1));
    assert!(
        evaluation_store::confirmed_failures(&db, &pid, Provider(ProviderId::Agy))
            .unwrap()
            .is_empty()
    );

    let mut cfg = fixture().config;
    cfg.idle_minutes = 1;
    let bundles = || evaluation_store::Bundles {
        skill: Ok("skill-v1".into()),
        qa: Ok("qa-v1".into()),
    };
    let read =
        || evaluation_store::access_with(&dir, &db, &pid, Signals::default(), None, false, bundles);
    let save = |rev, config| {
        evaluation_store::access_with(
            &dir,
            &db,
            &pid,
            Signals::default(),
            Some(Request {
                revision: rev,
                action: Action::Save { config },
            }),
            false,
            bundles,
        )
    };
    let tick =
        || evaluation_store::access_with(&dir, &db, &pid, Signals::default(), None, true, bundles);
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })
    .unwrap();
    save(0, cfg).unwrap();
    tick().unwrap();
    let used_after_enable = read().unwrap()["used"].as_u64().unwrap();
    assert_eq!(used_after_enable, 1);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE self_improvement_proposals \
             SET lesson = 'metadata edit', updated_at = '2099-01-01T00:00:00Z' \
             WHERE project_id = ?1 AND id = 'imp-gap-1'",
            [&pid],
        )?;
        Ok(())
    })
    .unwrap();
    tick().unwrap();
    assert_eq!(read().unwrap()["used"].as_u64().unwrap(), used_after_enable);

    db.record_impossible_task(
        &pid,
        "imp-gap-2",
        Some("dedup-gap-2"),
        &json!({
            "asked": "second confirmed failure",
            "wentWrong": "wrong result",
            "reasonCategory": "real_model_limit",
            "failedProvider": "claude",
            "provenance": "client",
        }),
    )
    .unwrap();
    tick().unwrap();
    let used_after_second = read().unwrap()["used"].as_u64().unwrap();
    assert_eq!(used_after_second, used_after_enable + 1);
    assert_eq!(read().unwrap()["history"][0]["reason"], "failure");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE self_improvement_proposals SET status = 'dismissed' \
             WHERE project_id = ?1 AND id = 'imp-gap-2'",
            [&pid],
        )?;
        Ok(())
    })
    .unwrap();
    tick().unwrap();
    assert_eq!(read().unwrap()["used"].as_u64().unwrap(), used_after_second);

    db.record_impossible_task(
        &pid,
        "imp-gap-1",
        Some("dedup-gap-1"),
        &json!({
            "asked": "secret raw prompt",
            "wentWrong": "reproduced again",
            "reasonCategory": "verification_gap",
            "sourceSessionId": sid,
            "provenance": "client",
        }),
    )
    .unwrap();
    tick().unwrap();
    let used_after_repeat = read().unwrap()["used"].as_u64().unwrap();
    assert_eq!(used_after_repeat, used_after_second + 1);
    assert_eq!(read().unwrap()["history"][0]["reason"], "failure");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET archived_at = NULL, updated_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })
    .unwrap();
    for _ in 0..2 {
        let t = db
            .append_session_turn_message(
                &sid,
                "messages",
                &json!({"text":"task"}),
                TurnOrigin::Host,
            )
            .unwrap();
        db.fail_session_turn(
            &sid,
            t["threadId"].as_str().unwrap(),
            t["turnId"].as_str().unwrap(),
            "turn_timeout",
            "timeout",
            None,
        )
        .unwrap();
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })
    .unwrap();
    tick().unwrap();
    let used_after_two_failures = read().unwrap()["used"].as_u64().unwrap();
    assert_eq!(used_after_two_failures, used_after_repeat + 1);

    let ok_turn = db
        .append_session_turn_message(
            &sid,
            "messages",
            &json!({"text":"recovered"}),
            TurnOrigin::Host,
        )
        .unwrap();
    db.complete_session_turn(
        &sid,
        ok_turn["threadId"].as_str().unwrap(),
        ok_turn["turnId"].as_str().unwrap(),
        "ok",
        None,
        None,
    )
    .unwrap();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET updated_at = '2020-01-01T00:00:00Z' WHERE id = ?1",
            [&sid],
        )?;
        Ok(())
    })
    .unwrap();
    tick().unwrap();
    assert_eq!(
        read().unwrap()["used"].as_u64().unwrap(),
        used_after_two_failures
    );

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE self_improvement_proposals \
             SET payload_json = json_set(payload_json, '$.reportCount', 'not-an-int') \
             WHERE project_id = ?1 AND id = 'imp-gap-1'",
            [&pid],
        )?;
        Ok(())
    })
    .unwrap();
    assert_eq!(observe().get("imp-gap-1"), Some(&1));

    let mut prev = Signals::default();
    let mut curr = Signals::default();
    let mut prev_map = BTreeMap::new();
    prev_map.insert("imp-gap-1".to_string(), 1);
    let mut curr_map = BTreeMap::new();
    curr_map.insert("imp-gap-1".to_string(), 2);
    prev.confirmed_failures
        .insert(Provider(ProviderId::Claude), prev_map);
    curr.confirmed_failures
        .insert(Provider(ProviderId::Claude), curr_map);
    assert!(curr.has_new_confirmed_failure(&prev));
    assert!(!prev.has_new_confirmed_failure(&curr));

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn approved_import_reserves_the_final_slot_across_idle_ticks() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Budget","path":dir}))
        .unwrap()
        .0
        .id;
    let request = |revision, action| {
        evaluation_store::access(
            &dir,
            &db,
            &pid,
            Signals::default(),
            Some(Request { revision, action }),
            false,
        )
    };
    let config = Config {
        monthly_limit: 1,
        ..fixture().config
    };
    request(0, Action::Save { config }).unwrap();
    let plan = request(1, Action::Approve {}).unwrap();
    evaluation_store::tick(&dir, &db, Signals::default());
    assert_eq!(request(2, Action::Evaluate {}), Err("monthly_limit"));
    let state = request(
        2,
        Action::Import {
            plan_id: plan["planId"].as_str().unwrap().into(),
            rows: serde_json::from_value(rows(0)).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(state["used"], 1);
    assert_eq!(state["history"][0]["reason"], "records");
    std::fs::remove_dir_all(dir).unwrap();
}

fn with_mcp(i: usize, status: &str, hash: &str) -> Value {
    let mut v = rows(i);
    for row in v
        .as_array_mut()
        .unwrap()
        .iter_mut()
        .filter(|r| r["arm"] == "post")
    {
        row["mcp"] = json!({"skillId":"diagnosing-bugs","skillHash":hash,"status":status});
    }
    v
}

#[test]
fn mcp_read_and_catalog_only_observations_do_not_affect_legacy_recommendations() {
    let mut s = fixture();
    let hash = digest(&"one");
    for i in 0..16 {
        let b = batch(&s, with_mcp(i, "read", &hash));
        assert!(b.valid(&s.config, &s.batches, None));
        s.batches.push(b);
    }
    let only = result(&s);
    assert_eq!(only["pairs"], 32);
    assert_eq!(only["decision"], "insufficient");
    assert_eq!(only["rounds"], 0);
    let mut v = with_mcp(16, "failed", &hash);
    v[3]["mcp"]["status"] = json!("listed");
    s.batches.push(batch(&s, v));
    s.batches
        .push(batch(&s, with_mcp(17, "read", &digest(&"two"))));
    s.batches.push(batch(&s, rows(18)));
    let results = scores(&s);
    let groups = results.as_array().unwrap();
    assert_eq!(groups.len(), 5);
    assert!(groups.iter().all(|g| g["decision"] == "insufficient"));
    assert_eq!(
        groups
            .iter()
            .filter(|g| g["mcp"]["status"] == "read")
            .count(),
        2
    );
    for status in ["failed", "listed"] {
        let trial = groups
            .iter()
            .find(|g| g["mcp"]["status"] == status)
            .unwrap();
        assert_eq!(trial["pairs"], 1);
    }
    assert_eq!(groups[0]["pairs"], 2);
    assert!(groups[0].get("mcp").is_none());
    assert!(
        json!(&s.batches.last().unwrap().rows)[1]
            .get("mcp")
            .is_none()
    );
}

#[test]
fn reject_unpaired_mcp_metadata_and_unknown_status() {
    let s = fixture();
    let valid = with_mcp(1, "read", &digest(&"one"));
    let mut pre = valid.clone();
    pre[0]["mcp"] = valid[1]["mcp"].clone();
    assert!(!batch(&s, pre).valid(&s.config, &[], None));
    let mut partial = valid.clone();
    partial[1].as_object_mut().unwrap().remove("mcp");
    assert!(!batch(&s, partial).valid(&s.config, &[], None));
    for field in ["skillId", "skillHash"] {
        let mut changed = valid.clone();
        changed[1]["mcp"][field] = json!("..");
        assert!(!batch(&s, changed).valid(&s.config, &[], None));
    }
    let mut mixed = valid.clone();
    mixed[1]["mcp"]["skillHash"] = json!(digest(&"other"));
    assert!(!batch(&s, mixed).valid(&s.config, &[], None));
    let mut unknown = valid;
    unknown[1]["mcp"]["status"] = json!("called");
    assert!(serde_json::from_value::<Vec<Row>>(unknown.clone()).is_err());
    unknown[1]["mcp"] = Value::Null;
    assert!(serde_json::from_value::<Vec<Row>>(unknown).is_err());
}

#[test]
fn evaluation_targets_are_the_registered_providers_and_their_aliases() {
    let targets = Config::default().providers;
    assert_eq!(targets.len(), ProviderId::ALL.len());
    for provider in ProviderId::ALL {
        let parsed: Provider = serde_json::from_value(serde_json::json!(provider.id())).unwrap();
        assert_eq!(parsed, Provider(*provider));
        assert_eq!(
            serde_json::to_value(parsed).unwrap(),
            serde_json::json!(provider.id())
        );
        for alias in provider.registration().aliases {
            let aliased: Provider = serde_json::from_value(serde_json::json!(alias)).unwrap();
            assert_eq!(aliased, parsed, "{alias}");
        }
    }
    assert!(serde_json::from_value::<Provider>(serde_json::json!("newcli")).is_err());
}

#[test]
fn every_registered_provider_scores_and_rejects_mismatched_provider_rows() {
    for provider in ProviderId::ALL {
        let mut s = State::default();
        s.config.enabled = true;
        s.config.providers = vec![Provider(*provider)];
        s.signals.skill = digest(&"v1");
        s.signals
            .models
            .insert(Provider(*provider), vec!["test-1".into()]);
        let make_rows = |provider_id: &str, i: usize| {
            let mut list = vec![];
            for t in ["simple", "complex"] {
                for a in ["pre", "post"] {
                    list.push(json!({
                        "provider": provider_id,
                        "model": "test-1",
                        "task": t,
                        "arm": a,
                        "passed": true,
                        "tokens": if a == "pre" { 50 } else { 100 },
                        "elapsedMs": 200,
                        "runId": format!("trial-{i}-{t}-{a}"),
                        "delivered": true,
                        "completed": true,
                        "inputHash": format!("{:x}{}", i % 16, &digest(&(i, t))[1..]),
                        "graderHash": digest(&t),
                        "evidenceHash": digest(&(i, t, a)),
                    }));
                }
            }
            json!(list)
        };
        let b = batch(&s, make_rows(provider.id(), 0));
        assert!(b.valid(&s.config, &[], None), "{}", provider.id());
        s.batches.push(b);
        let scored = result(&s);
        assert_eq!(scored["decision"], "insufficient", "{}", provider.id());
        assert_eq!(scored["pairs"], 2, "{}", provider.id());
        let other = ProviderId::ALL
            .iter()
            .find(|other| **other != *provider)
            .copied();
        if let Some(other_id) = other {
            let mismatched = batch(&s, make_rows(other_id.id(), 1));
            assert!(!mismatched.valid(&s.config, &[], None), "{}", provider.id());
        }
        assert!(
            serde_json::from_value::<Vec<Row>>(make_rows("newcli", 2)).is_err(),
            "{}",
            provider.id()
        );
    }
}

fn cli_fixture() -> State {
    let mut s = fixture();
    s.signals.qa = Some(qa_hash().unwrap());
    s.signals
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v1"));
    s
}

fn cli_rows(i: usize, qa: &str, cli_h: &str, perm_h: &str, set_h: &str) -> Value {
    let mut rows = vec![];
    for t in ["simple", "complex"] {
        for a in ["pre", "post"] {
            let light = a == "post";
            rows.push(json!({
                "provider": "claude",
                "model": "test-1",
                "task": t,
                "arm": a,
                "passed": true,
                "tokens": if light { 50 } else { 100 },
                "elapsedMs": 200,
                "runId": format!("cli-trial-{i}-{t}-{a}"),
                "delivered": true,
                "completed": true,
                "inputHash": format!("{:x}{}", i % 16, &digest(&("cli", i, t))[1..]),
                "graderHash": digest(&("cli-grader", t)),
                "evidenceHash": digest(&("cli-ev", i, t, a)),
                "profile": {
                    "qaHash": qa,
                    "cliHash": cli_h,
                    "permissionsHash": perm_h,
                    "settingsHash": set_h,
                    "checksPassed": true,
                    "reportMatched": true,
                    "sideEffects": 0,
                    "cacheRead": if light { 5 } else { 10 },
                    "cacheWrite": if light { 2 } else { 4 },
                    "toolCalls": if light { 3 } else { 4 },
                    "redirects": if light { 0 } else { 1 },
                }
            }));
        }
    }
    json!(rows)
}

fn cli_batch(s: &State, rows: Value) -> Batch {
    Batch::new_for_axis(
        s.signals.cli_binding(s.cli_epoch),
        Some(Axis::Cli),
        serde_json::from_value(rows).unwrap(),
    )
}

fn cli_result(s: &State) -> Value {
    scores(s)
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["axis"] == "cli")
        .cloned()
        .unwrap()
}

#[test]
fn cli_profile_recommendation_gates_and_metrics_aggregation() {
    let mut s = cli_fixture();
    let qa = s.signals.qa.clone().unwrap();
    let cli_h = digest(&"claude-bin");
    let perm_h = digest(&"perm-1");
    let set_h = digest(&"set-1");
    for i in 0..15 {
        let b = cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_h, &set_h));
        assert!(b.valid(&s.config, &s.batches, Some(&qa)));
        s.batches.push(b);
    }
    assert_eq!(cli_result(&s)["decision"], "insufficient");
    assert!(result(&s).get("axis").is_none());
    assert!(result(&s)["before"].is_null());

    s.batches
        .push(cli_batch(&s, cli_rows(15, &qa, &cli_h, &perm_h, &set_h)));
    let rec = cli_result(&s);
    assert_eq!(rec["axis"], "cli");
    assert!(rec.get("mcp").is_none());
    assert_eq!(rec["decision"], "recommend");
    assert_eq!(rec["reducedTasks"], json!(["simple", "complex"]));
    assert_eq!(rec["rounds"], 2);
    assert_eq!(rec["pairs"], 32);
    assert_eq!(
        rec["before"],
        json!({
            "passed": 32,
            "tokens": 3200,
            "elapsedMs": 6400,
            "checksPassed": 32,
            "reportMatched": 32,
            "sideEffects": 0,
            "cacheRead": 320,
            "cacheWrite": 128,
            "toolCalls": 128,
            "redirects": 32,
        })
    );
    assert_eq!(
        rec["after"],
        json!({
            "passed": 32,
            "tokens": 1600,
            "elapsedMs": 6400,
            "checksPassed": 32,
            "reportMatched": 32,
            "sideEffects": 0,
            "cacheRead": 160,
            "cacheWrite": 64,
            "toolCalls": 96,
            "redirects": 0,
        })
    );

    let base = cli_rows(0, &qa, &cli_h, &perm_h, &set_h);

    let mut slower = base.clone();
    slower[1]["elapsedMs"] = json!(201);
    s.batches[0] = cli_batch(&s, slower);
    assert_eq!(cli_result(&s)["reducedTasks"], json!(["complex"]));

    let mut more_tools = base.clone();
    more_tools[1]["profile"]["toolCalls"] = json!(5);
    s.batches[0] = cli_batch(&s, more_tools);
    assert_eq!(cli_result(&s)["reducedTasks"], json!(["complex"]));

    let mut more_redirects = base.clone();
    more_redirects[1]["profile"]["redirects"] = json!(2);
    s.batches[0] = cli_batch(&s, more_redirects);
    assert_eq!(cli_result(&s)["reducedTasks"], json!(["complex"]));

    let mut no_token_drop = base.clone();
    no_token_drop[1]["tokens"] = json!(100);
    no_token_drop[3]["tokens"] = json!(100);
    s.batches[0] = cli_batch(&s, no_token_drop);
    assert_eq!(cli_result(&s)["decision"], "keep");

    let mut both_side_effects = base.clone();
    both_side_effects[0]["profile"]["sideEffects"] = json!(1);
    both_side_effects[1]["profile"]["sideEffects"] = json!(1);
    both_side_effects[2]["profile"]["sideEffects"] = json!(1);
    both_side_effects[3]["profile"]["sideEffects"] = json!(1);
    s.batches[0] = cli_batch(&s, both_side_effects);
    assert_eq!(cli_result(&s)["decision"], "keep");

    for regress in [
        (|v: &mut Value| v[1]["passed"] = json!(false)) as fn(&mut Value),
        |v: &mut Value| v[1]["profile"]["checksPassed"] = json!(false),
        |v: &mut Value| v[1]["profile"]["reportMatched"] = json!(false),
        |v: &mut Value| v[1]["profile"]["sideEffects"] = json!(1),
    ] {
        let mut mutated = base.clone();
        regress(&mut mutated);
        s.batches[0] = cli_batch(&s, mutated);
        assert_eq!(cli_result(&s)["decision"], "regression");
    }

    let mut missing_tokens = base.clone();
    missing_tokens[1]["tokens"] = Value::Null;
    s.batches[0] = cli_batch(&s, missing_tokens);
    assert_eq!(cli_result(&s)["decision"], "insufficient");
    assert_eq!(cli_result(&s)["after"]["tokens"], Value::Null);

    let mut incomplete = base;
    incomplete[1]["completed"] = json!(false);
    s.batches[0] = cli_batch(&s, incomplete);
    assert_eq!(cli_result(&s)["decision"], "insufficient");
    assert_eq!(cli_result(&s)["after"], Value::Null);
}

#[test]
fn cli_profile_validation_rejects_mixed_axes_hashes_bounds_and_mcp() {
    assert!(
        serde_json::from_value::<Request>(json!({"action":"approveprofile","revision":0})).is_ok()
    );
    assert!(
        serde_json::from_value::<Request>(
            json!({"action":"approveprofile","revision":0,"axis":"cli"})
        )
        .is_err()
    );
    assert!(
        serde_json::from_value::<Request>(json!({"action":"import","revision":0,"rows":[]}))
            .is_err()
    );

    let s = cli_fixture();
    let qa = s.signals.qa.clone().unwrap();
    let cli_h = digest(&"claude-bin");
    let perm_h = digest(&"perm-1");
    let set_h = digest(&"set-1");
    let valid = cli_rows(0, &qa, &cli_h, &perm_h, &set_h);

    assert!(!batch(&s, valid.clone()).valid(&s.config, &[], None));
    assert!(!cli_batch(&s, rows(0)).valid(&s.config, &[], Some(&qa)));
    assert!(!cli_batch(&s, valid.clone()).valid(&s.config, &[], Some(&digest(&"other-qa"))));
    assert!(!cli_batch(&s, valid.clone()).valid(&s.config, &[], None));

    let mut with_mcp_row = valid.clone();
    with_mcp_row[1]["mcp"] =
        json!({"skillId":"diagnosing-bugs","skillHash":digest(&"mcp"),"status":"read"});
    assert!(!cli_batch(&s, with_mcp_row).valid(&s.config, &[], Some(&qa)));

    for hash_field in ["qaHash", "cliHash", "permissionsHash", "settingsHash"] {
        let mut mismatch = valid.clone();
        mismatch[1]["profile"][hash_field] = json!(digest(&("mismatch", hash_field)));
        assert!(
            !cli_batch(&s, mismatch).valid(&s.config, &[], Some(&qa)),
            "{hash_field}"
        );
        let mut bad_hex = valid.clone();
        for r in bad_hex.as_array_mut().unwrap() {
            r["profile"][hash_field] = json!("ABCDEF");
        }
        assert!(
            !cli_batch(&s, bad_hex).valid(&s.config, &[], Some(&qa)),
            "{hash_field}"
        );
    }

    for count_field in [
        "sideEffects",
        "cacheRead",
        "cacheWrite",
        "toolCalls",
        "redirects",
    ] {
        let mut over = valid.clone();
        over[0]["profile"][count_field] = json!(1_000_000_001u64);
        assert!(
            !cli_batch(&s, over).valid(&s.config, &[], Some(&qa)),
            "{count_field}"
        );
        let mut negative = valid.clone();
        negative[0]["profile"][count_field] = json!(-1);
        assert!(
            serde_json::from_value::<Vec<Row>>(negative).is_err(),
            "{count_field}"
        );
    }

    let mut null_profile = valid.clone();
    null_profile[0]["profile"] = Value::Null;
    assert!(serde_json::from_value::<Vec<Row>>(null_profile).is_err());

    let accepted = cli_batch(&s, valid.clone());
    assert!(accepted.valid(&s.config, &[], Some(&qa)));
    assert!(!cli_batch(&s, valid).valid(&s.config, &[accepted], Some(&qa)));
}

#[test]
fn cli_profile_plan_invalidation_env_separation_and_legacy_readability() {
    let mut s = cli_fixture();
    let qa = s.signals.qa.clone().unwrap();
    let cli_h = digest(&"claude-bin");
    let perm_a = digest(&"perm-a");
    let perm_b = digest(&"perm-b");
    let set_h = digest(&"set-1");
    let now = Utc::now();

    s.apply("p", Action::ApproveProfile {}, now).unwrap();
    let plan = s.plan.as_ref().unwrap();
    assert_eq!(plan.axis, Some(Axis::Cli));
    assert_eq!(plan.qa_hash.as_deref(), Some(qa.as_str()));
    assert_eq!(plan.skill_hash, s.signals.skill);
    let plan_id = plan.id.clone();

    assert_eq!(
        s.apply("p", Action::Approve {}, now),
        Err("plan_already_open")
    );
    assert_eq!(
        s.apply(
            "p",
            Action::Import {
                plan_id: plan_id.clone(),
                rows: serde_json::from_value(rows(0)).unwrap(),
            },
            now,
        ),
        Err("invalid_evidence")
    );
    assert_eq!(
        s.apply(
            "q",
            Action::Import {
                plan_id: plan_id.clone(),
                rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_a, &set_h)).unwrap(),
            },
            now,
        ),
        Err("stale_plan")
    );
    assert_eq!(
        s.apply(
            "p",
            Action::Import {
                plan_id: "wrong-plan-id".into(),
                rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_a, &set_h)).unwrap(),
            },
            now,
        ),
        Err("stale_plan")
    );
    assert_eq!(
        s.apply(
            "p",
            Action::Import {
                plan_id: plan_id.clone(),
                rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_a, &set_h)).unwrap(),
            },
            now + chrono::Duration::hours(24),
        ),
        Err("stale_plan")
    );

    s.apply(
        "p",
        Action::Import {
            plan_id,
            rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_a, &set_h)).unwrap(),
        },
        now,
    )
    .unwrap();
    assert!(s.plan.is_none());

    for i in 1..9 {
        s.batches
            .insert(0, cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_a, &set_h)));
    }
    for i in 9..16 {
        s.batches
            .insert(0, cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_b, &set_h)));
    }
    let split_results = scores(&s);
    let cli_groups: Vec<_> = split_results
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["axis"] == "cli")
        .collect();
    assert_eq!(cli_groups.len(), 1);
    assert_eq!(cli_groups[0]["decision"], "insufficient");
    assert_eq!(cli_groups[0]["pairs"], 14);

    s.batches.clear();
    for i in 0..16 {
        s.batches
            .push(cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_a, &set_h)));
    }
    assert_eq!(cli_result(&s)["decision"], "recommend");

    for change in [
        (|sig: &mut Signals| {
            sig.models.insert(
                Provider(ProviderId::Claude),
                vec!["test-1".into(), "test-2".into()],
            );
        }) as fn(&mut Signals),
        |sig: &mut Signals| {
            sig.cli
                .insert(Provider(ProviderId::Claude), digest(&"cli-v2"));
        },
        |sig: &mut Signals| {
            sig.qa = Some(digest(&"qa-v2"));
        },
    ] {
        let mut branch = cli_fixture();
        branch.batches = (0..16)
            .map(|i| cli_batch(&branch, cli_rows(i, &qa, &cli_h, &perm_a, &set_h)))
            .collect();
        branch.apply("p", Action::ApproveProfile {}, now).unwrap();
        let open_id = branch.plan.as_ref().unwrap().id.clone();
        let mut next = branch.signals.clone();
        change(&mut next);
        branch.observe(next);
        assert!(branch.plan.is_none());
        assert_eq!(
            branch.apply(
                "p",
                Action::Import {
                    plan_id: open_id,
                    rows: serde_json::from_value(cli_rows(16, &qa, &cli_h, &perm_a, &set_h))
                        .unwrap(),
                },
                now,
            ),
            Err("plan_required")
        );
        assert_eq!(cli_result(&branch)["decision"], "unmeasured");
    }

    #[derive(Serialize)]
    struct LegacySignals {
        skill: String,
        cli: BTreeMap<Provider, String>,
        models: BTreeMap<Provider, Vec<String>>,
        failures: BTreeMap<Provider, String>,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyMetrics {
        passed: usize,
        tokens: Option<u64>,
        elapsed_ms: u64,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacySummary {
        provider: Provider,
        model: String,
        decision: String,
        pairs: usize,
        rounds: usize,
        before: Option<LegacyMetrics>,
        after: Option<LegacyMetrics>,
        reduced_tasks: Vec<score::Task>,
    }
    #[derive(Serialize)]
    struct LegacyRun {
        at: DateTime<Utc>,
        reason: Reason,
        results: Vec<LegacySummary>,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyBatch {
        binding: String,
        rows: Vec<Row>,
        seal: String,
    }
    #[derive(Serialize)]
    struct LegacyState {
        revision: u64,
        config: Config,
        previous: Option<Config>,
        signals: LegacySignals,
        pending: Option<Reason>,
        month: String,
        used: u16,
        history: Vec<LegacyRun>,
        plan: Option<Plan>,
        batches: Vec<LegacyBatch>,
    }
    #[derive(Serialize)]
    struct LegacySaved {
        project: String,
        state: LegacyState,
        checksum: String,
    }

    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Legacy","path":dir}))
        .unwrap()
        .0
        .id;
    let skill = skill_hash().unwrap();
    let legacy_binding = digest(&(&skill, &BTreeMap::<Provider, String>::new()));
    let legacy_rows: Vec<Row> = serde_json::from_value(rows(0)).unwrap();
    let legacy_seal = digest(&(&legacy_binding, &legacy_rows));
    let mut legacy_models = BTreeMap::new();
    legacy_models.insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    let legacy_state = LegacyState {
        revision: 2,
        config: fixture().config,
        previous: Some(Config::default()),
        signals: LegacySignals {
            skill,
            cli: BTreeMap::new(),
            models: legacy_models,
            failures: BTreeMap::new(),
        },
        pending: None,
        month: now.format("%Y-%m").to_string(),
        used: 1,
        history: vec![LegacyRun {
            at: now,
            reason: Reason::Records,
            results: vec![LegacySummary {
                provider: Provider(ProviderId::Claude),
                model: "test-1".into(),
                decision: "insufficient".into(),
                pairs: 2,
                rounds: 0,
                before: Some(LegacyMetrics {
                    passed: 2,
                    tokens: Some(100),
                    elapsed_ms: 400,
                }),
                after: Some(LegacyMetrics {
                    passed: 2,
                    tokens: Some(200),
                    elapsed_ms: 400,
                }),
                reduced_tasks: vec![],
            }],
        }],
        plan: None,
        batches: vec![LegacyBatch {
            binding: legacy_binding,
            rows: legacy_rows,
            seal: legacy_seal,
        }],
    };
    let saved = LegacySaved {
        project: pid.clone(),
        checksum: digest(&(&pid, &legacy_state)),
        state: legacy_state,
    };
    let eval_root = dir.join(evaluation_store::ROOT);
    std::fs::create_dir_all(&eval_root).unwrap();
    std::fs::write(
        eval_root.join(format!("{}.json", digest(&pid))),
        serde_json::to_vec(&saved).unwrap(),
    )
    .unwrap();

    let loaded =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    assert_eq!(loaded["revision"], 2);
    assert_eq!(loaded["history"][0]["results"][0]["pairs"], 2);
    assert!(loaded["history"][0]["results"][0].get("axis").is_none());

    let evaluated = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: 2,
            action: Action::Evaluate {},
        }),
        false,
    )
    .unwrap();
    assert_eq!(evaluated["revision"], 3);
    assert_eq!(evaluated["history"][0]["results"][0]["pairs"], 2);
    assert!(evaluated["history"][0]["results"][0].get("axis").is_none());

    let approved = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: 3,
            action: Action::ApproveProfile {},
        }),
        false,
    )
    .unwrap();
    assert_eq!(approved["plan"]["axis"], "cli");
    assert_eq!(approved["plan"]["qaHash"], qa_hash().unwrap());
    assert_eq!(approved["plan"]["projectId"], pid);

    let restored = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: 4,
            action: Action::Restore {},
        }),
        false,
    )
    .unwrap();
    assert!(restored["plan"].is_null());
    assert_eq!(restored["config"]["enabled"], false);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cli_profile_env_transition_retires_prior_recommendation_without_reactivation() {
    let mut s = cli_fixture();
    s.config.monthly_limit = 32;
    let qa = s.signals.qa.clone().unwrap();
    let cli_h = digest(&"claude-bin");
    let perm_a = digest(&"perm-a");
    let perm_b = digest(&"perm-b");
    let set_a = digest(&"set-a");
    let set_b = digest(&"set-b");
    let now = Utc::now();
    let import_one = |state: &mut State, i: usize, perm: &str, set: &str| {
        state.apply("p", Action::ApproveProfile {}, now).unwrap();
        let plan_id = state.plan.as_ref().unwrap().id.clone();
        state
            .apply(
                "p",
                Action::Import {
                    plan_id,
                    rows: serde_json::from_value(cli_rows(i, &qa, &cli_h, perm, set)).unwrap(),
                },
                now,
            )
            .unwrap();
    };
    let latest_cli = |state: &State| -> Vec<Value> {
        json!(&state.history[0].results)
            .as_array()
            .unwrap()
            .iter()
            .filter(|entry| entry["axis"] == "cli")
            .cloned()
            .collect()
    };

    for i in 0..16 {
        import_one(&mut s, i, &perm_a, &set_a);
    }
    let rec_a = latest_cli(&s);
    assert_eq!(rec_a.len(), 1);
    assert_eq!(rec_a[0]["decision"], "recommend");
    assert_eq!(rec_a[0]["pairs"], 32);

    import_one(&mut s, 16, &perm_b, &set_a);
    let after_b = latest_cli(&s);
    assert_eq!(after_b.len(), 1);
    assert_eq!(after_b[0]["decision"], "insufficient");
    assert_eq!(after_b[0]["pairs"], 2);
    assert_eq!(after_b[0]["reducedTasks"], json!([]));

    import_one(&mut s, 17, &perm_a, &set_a);
    let after_a_again = latest_cli(&s);
    assert_eq!(after_a_again.len(), 1);
    assert_eq!(after_a_again[0]["decision"], "insufficient");
    assert_eq!(after_a_again[0]["pairs"], 2);
    assert_eq!(after_a_again[0]["reducedTasks"], json!([]));

    import_one(&mut s, 18, &perm_a, &set_b);
    let after_set_b = latest_cli(&s);
    assert_eq!(after_set_b.len(), 1);
    assert_eq!(after_set_b[0]["decision"], "insufficient");
    assert_eq!(after_set_b[0]["pairs"], 2);
}

#[test]
fn missing_qa_keeps_legacy_axis_working_and_blocks_cli_with_qa_missing() {
    assert_eq!(error_status("qa_missing"), StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        error_status("skill_missing"),
        StatusCode::SERVICE_UNAVAILABLE
    );

    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"OptionalQa","path":dir}))
        .unwrap()
        .0
        .id;
    let skill = skill_hash().unwrap();
    let qa = qa_hash().unwrap();
    let mut discovered = Signals::default();
    discovered
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);

    let req_no_qa = |revision, action| {
        evaluation_store::access_with(
            &dir,
            &db,
            &pid,
            discovered.clone(),
            Some(Request { revision, action }),
            false,
            || evaluation_store::Bundles {
                skill: Ok(skill.clone()),
                qa: Err("qa_missing"),
            },
        )
    };

    let saved = req_no_qa(
        0,
        Action::Save {
            config: fixture().config,
        },
    )
    .unwrap();
    assert_eq!(saved["revision"], 1);

    let legacy_plan = req_no_qa(1, Action::Approve {}).unwrap();
    let legacy_plan_id = legacy_plan["planId"].as_str().unwrap().to_owned();
    let imported = req_no_qa(
        2,
        Action::Import {
            plan_id: legacy_plan_id,
            rows: serde_json::from_value(rows(0)).unwrap(),
        },
    )
    .unwrap();
    assert_eq!(imported["revision"], 3);
    assert_eq!(imported["history"][0]["results"][0]["pairs"], 2);
    assert!(imported["history"][0]["results"][0].get("axis").is_none());

    let evaluated = req_no_qa(3, Action::Evaluate {}).unwrap();
    assert_eq!(evaluated["revision"], 4);
    assert_eq!(evaluated["history"][0]["results"][0]["pairs"], 2);

    assert_eq!(req_no_qa(4, Action::ApproveProfile {}), Err("qa_missing"));

    assert_eq!(
        evaluation_store::access_with(
            &dir,
            &db,
            &pid,
            discovered.clone(),
            Some(Request {
                revision: 4,
                action: Action::Evaluate {},
            }),
            false,
            || evaluation_store::Bundles {
                skill: Err("skill_missing"),
                qa: Ok(qa.clone()),
            },
        ),
        Err("skill_missing")
    );

    let cli_plan = evaluation_store::access_with(
        &dir,
        &db,
        &pid,
        discovered.clone(),
        Some(Request {
            revision: 4,
            action: Action::ApproveProfile {},
        }),
        false,
        || evaluation_store::Bundles {
            skill: Ok(skill.clone()),
            qa: Ok(qa.clone()),
        },
    )
    .unwrap();
    let cli_plan_id = cli_plan["planId"].as_str().unwrap().to_owned();
    let cli_h = digest(&"claude-bin");
    let perm_h = digest(&"perm-1");
    let set_h = digest(&"set-1");
    assert_eq!(
        req_no_qa(
            5,
            Action::Import {
                plan_id: cli_plan_id,
                rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_h, &set_h)).unwrap(),
            },
        ),
        Err("qa_missing")
    );

    let auto =
        evaluation_store::access_with(&dir, &db, &pid, discovered.clone(), None, true, || {
            evaluation_store::Bundles {
                skill: Ok(skill.clone()),
                qa: Err("qa_missing"),
            }
        })
        .unwrap();
    assert!(auto.is_null());
    let after_auto =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    assert!(after_auto["plan"].is_null());
    assert_eq!(after_auto["history"][0]["results"][0]["pairs"], 2);

    let mut s = cli_fixture();
    for i in 0..16 {
        s.batches
            .insert(0, cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_h, &set_h)));
    }
    assert_eq!(cli_result(&s)["decision"], "recommend");
    let mut no_qa_signals = s.signals.clone();
    no_qa_signals.qa = None;
    s.observe(no_qa_signals);
    assert_eq!(cli_result(&s)["decision"], "unmeasured");
    assert_eq!(cli_result(&s)["pairs"], 0);

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cli_win_requires_clean_pre_baseline_without_breaking_regression() {
    let mut s = cli_fixture();
    let qa = s.signals.qa.clone().unwrap();
    let cli_h = digest(&"claude-bin");
    let perm_h = digest(&"perm-1");
    let set_h = digest(&"set-1");

    for i in 0..16 {
        let mut v = cli_rows(i, &qa, &cli_h, &perm_h, &set_h);
        for row in v
            .as_array_mut()
            .unwrap()
            .iter_mut()
            .filter(|r| r["arm"] == "pre")
        {
            row["profile"]["checksPassed"] = json!(false);
        }
        s.batches.push(cli_batch(&s, v));
    }
    let all_pre_failed = cli_result(&s);
    assert_eq!(all_pre_failed["decision"], "keep");
    assert_eq!(all_pre_failed["reducedTasks"], json!([]));
    assert_eq!(all_pre_failed["rounds"], 2);
    assert_eq!(all_pre_failed["before"]["checksPassed"], 0);
    assert_eq!(all_pre_failed["after"]["checksPassed"], 32);

    s.batches.clear();
    for i in 0..16 {
        s.batches
            .push(cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_h, &set_h)));
    }
    assert_eq!(cli_result(&s)["decision"], "recommend");
    let base = cli_rows(0, &qa, &cli_h, &perm_h, &set_h);

    let mut pre_report_mismatch_simple = base.clone();
    pre_report_mismatch_simple[0]["profile"]["reportMatched"] = json!(false);
    s.batches[0] = cli_batch(&s, pre_report_mismatch_simple);
    let simple_blocked = cli_result(&s);
    assert_eq!(simple_blocked["decision"], "recommend");
    assert_eq!(simple_blocked["reducedTasks"], json!(["complex"]));

    let mut pre_report_mismatch_both = base.clone();
    pre_report_mismatch_both[0]["profile"]["reportMatched"] = json!(false);
    pre_report_mismatch_both[2]["profile"]["reportMatched"] = json!(false);
    s.batches[0] = cli_batch(&s, pre_report_mismatch_both);
    let report_blocked = cli_result(&s);
    assert_eq!(report_blocked["decision"], "keep");
    assert_eq!(report_blocked["reducedTasks"], json!([]));
    assert_eq!(report_blocked["before"]["reportMatched"], 30);
    assert_eq!(report_blocked["after"]["reportMatched"], 32);

    let mut pre_side_effects = base.clone();
    pre_side_effects[0]["profile"]["sideEffects"] = json!(1);
    pre_side_effects[2]["profile"]["sideEffects"] = json!(1);
    s.batches[0] = cli_batch(&s, pre_side_effects);
    let side_effect_blocked = cli_result(&s);
    assert_eq!(side_effect_blocked["decision"], "keep");
    assert_eq!(side_effect_blocked["reducedTasks"], json!([]));
    assert_eq!(side_effect_blocked["before"]["sideEffects"], 2);
    assert_eq!(side_effect_blocked["after"]["sideEffects"], 0);

    let mut pre_failed_passed = base.clone();
    pre_failed_passed[0]["passed"] = json!(false);
    pre_failed_passed[2]["passed"] = json!(false);
    s.batches[0] = cli_batch(&s, pre_failed_passed);
    assert_eq!(cli_result(&s)["decision"], "keep");
    assert_eq!(cli_result(&s)["reducedTasks"], json!([]));

    let mut post_regressed = base;
    post_regressed[1]["profile"]["checksPassed"] = json!(false);
    s.batches[0] = cli_batch(&s, post_regressed);
    assert_eq!(cli_result(&s)["decision"], "regression");
    assert_eq!(cli_result(&s)["reducedTasks"], json!([]));
}

#[test]
fn stale_cli_recommendations_and_plans_are_not_exposed_across_refresh_paths() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Refresh","path":dir}))
        .unwrap()
        .0
        .id;
    let qa = qa_hash().unwrap();
    let cli_h = digest(&"claude-bin-v1");
    let cli_h_v2 = digest(&"claude-bin-v2");
    let perm_h = digest(&"perm-1");
    let set_h = digest(&"set-1");

    let mut discovered_v1 = Signals::default();
    discovered_v1
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v1"));
    discovered_v1
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);

    let mut discovered_v2_model = discovered_v1.clone();
    discovered_v2_model.models.insert(
        Provider(ProviderId::Claude),
        vec!["test-1".into(), "test-2".into()],
    );

    let mut discovered_v2_cli = discovered_v1.clone();
    discovered_v2_cli
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v2"));

    let find_cli = |entry: &Value| {
        entry["results"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["axis"] == "cli")
            .cloned()
            .unwrap()
    };

    let config = Config {
        monthly_limit: 50,
        ..fixture().config
    };
    let saved = evaluation_store::access(
        &dir,
        &db,
        &pid,
        discovered_v1.clone(),
        Some(Request {
            revision: 0,
            action: Action::Save { config },
        }),
        false,
    )
    .unwrap();
    let mut rev = saved["revision"].as_u64().unwrap();

    let mut latest = Value::Null;
    for i in 0..16 {
        let approved = evaluation_store::access(
            &dir,
            &db,
            &pid,
            discovered_v1.clone(),
            Some(Request {
                revision: rev,
                action: Action::ApproveProfile {},
            }),
            false,
        )
        .unwrap();
        rev = approved["revision"].as_u64().unwrap();
        let plan_id = approved["planId"].as_str().unwrap().to_owned();
        latest = evaluation_store::access(
            &dir,
            &db,
            &pid,
            discovered_v1.clone(),
            Some(Request {
                revision: rev,
                action: Action::Import {
                    plan_id,
                    rows: serde_json::from_value(cli_rows(i, &qa, &cli_h, &perm_h, &set_h))
                        .unwrap(),
                },
            }),
            false,
        )
        .unwrap();
        rev = latest["revision"].as_u64().unwrap();
    }
    let rec = find_cli(&latest["history"][0]);
    assert_eq!(rec["decision"], "recommend");
    assert_eq!(rec["reducedTasks"], json!(["simple", "complex"]));
    assert_eq!(rec["pairs"], 32);
    assert_eq!(rec["before"]["tokens"], 3200);
    assert_eq!(rec["after"]["tokens"], 1600);
    assert!(latest["history"][0].get("bindings").is_none());
    assert_eq!(latest["pending"], false);

    let open_plan = evaluation_store::access(
        &dir,
        &db,
        &pid,
        discovered_v1.clone(),
        Some(Request {
            revision: rev,
            action: Action::ApproveProfile {},
        }),
        false,
    )
    .unwrap();
    rev = open_plan["revision"].as_u64().unwrap();
    assert!(!open_plan["planId"].is_null());

    let unchanged_before_drift =
        evaluation_store::access(&dir, &db, &pid, discovered_v1.clone(), None, false).unwrap();
    assert_eq!(unchanged_before_drift["revision"], rev);
    assert!(!unchanged_before_drift["planId"].is_null());
    assert_eq!(
        find_cli(&unchanged_before_drift["history"][0])["decision"],
        "recommend"
    );

    for changed in [&discovered_v2_model, &discovered_v2_cli] {
        let got = evaluation_store::access(&dir, &db, &pid, changed.clone(), None, false).unwrap();
        rev += 1;
        assert_eq!(got["revision"], rev);
        assert_eq!(got["pending"], true);
        assert!(got["plan"].is_null());
        assert!(got["planId"].is_null());
        let stale = find_cli(&got["history"][0]);
        assert_eq!(stale["decision"], "insufficient");
        assert_eq!(stale["reducedTasks"], json!([]));
        assert_eq!(stale["pairs"], 32);
        assert_eq!(stale["rounds"], 2);
        assert_eq!(stale["before"]["tokens"], 3200);
        assert_eq!(stale["after"]["tokens"], 1600);
        assert!(got["history"][0].get("bindings").is_none());
    }

    let reverted_get =
        evaluation_store::access(&dir, &db, &pid, discovered_v1.clone(), None, false).unwrap();
    rev += 1;
    assert_eq!(reverted_get["revision"], rev);
    assert!(reverted_get["plan"].is_null());
    assert!(reverted_get["planId"].is_null());
    assert_eq!(
        find_cli(&reverted_get["history"][0])["decision"],
        "insufficient"
    );

    let unchanged_after_revert =
        evaluation_store::access(&dir, &db, &pid, discovered_v1.clone(), None, false).unwrap();
    assert_eq!(unchanged_after_revert["revision"], rev);

    db.create_session(
        &json!({"projectId":pid,"title":"Busy","provider":"claude"}),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .unwrap();
    evaluation_store::tick(&dir, &db, discovered_v2_model.clone());

    let after_restart =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    rev = after_restart["revision"].as_u64().unwrap();
    assert_eq!(after_restart["pending"], true);
    assert!(after_restart["plan"].is_null());
    assert_eq!(
        find_cli(&after_restart["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(
        find_cli(&after_restart["history"][0])["reducedTasks"],
        json!([])
    );
    assert_eq!(
        find_cli(&after_restart["history"][0])["before"]["tokens"],
        3200
    );

    let disabled = evaluation_store::access(
        &dir,
        &db,
        &pid,
        discovered_v2_model,
        Some(Request {
            revision: rev,
            action: Action::Save {
                config: Config::default(),
            },
        }),
        false,
    )
    .unwrap();
    rev = disabled["revision"].as_u64().unwrap();
    assert_eq!(disabled["config"]["enabled"], false);
    assert_eq!(disabled["pending"], false);
    assert!(disabled["plan"].is_null());
    assert_eq!(
        find_cli(&disabled["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(find_cli(&disabled["history"][0])["reducedTasks"], json!([]));

    let restored = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: rev,
            action: Action::Restore {},
        }),
        false,
    )
    .unwrap();
    rev = restored["revision"].as_u64().unwrap();
    assert_eq!(restored["config"]["enabled"], true);
    assert_eq!(restored["pending"], true);
    assert!(restored["plan"].is_null());
    assert_eq!(
        find_cli(&restored["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(find_cli(&restored["history"][0])["reducedTasks"], json!([]));
    assert_eq!(find_cli(&restored["history"][0])["pairs"], 32);

    let mut v2_latest = Value::Null;
    for i in 16..32 {
        let approved = evaluation_store::access(
            &dir,
            &db,
            &pid,
            discovered_v2_cli.clone(),
            Some(Request {
                revision: rev,
                action: Action::ApproveProfile {},
            }),
            false,
        )
        .unwrap();
        rev = approved["revision"].as_u64().unwrap();
        let plan_id = approved["planId"].as_str().unwrap().to_owned();
        v2_latest = evaluation_store::access(
            &dir,
            &db,
            &pid,
            discovered_v2_cli.clone(),
            Some(Request {
                revision: rev,
                action: Action::Import {
                    plan_id,
                    rows: serde_json::from_value(cli_rows(i, &qa, &cli_h_v2, &perm_h, &set_h))
                        .unwrap(),
                },
            }),
            false,
        )
        .unwrap();
        rev = v2_latest["revision"].as_u64().unwrap();
    }
    assert_eq!(find_cli(&v2_latest["history"][0])["decision"], "recommend");

    let v2_plan = evaluation_store::access(
        &dir,
        &db,
        &pid,
        discovered_v2_cli,
        Some(Request {
            revision: rev,
            action: Action::ApproveProfile {},
        }),
        false,
    )
    .unwrap();
    assert!(!v2_plan["planId"].is_null());

    let reverted_get =
        evaluation_store::access(&dir, &db, &pid, discovered_v1.clone(), None, false).unwrap();
    assert!(reverted_get["plan"].is_null());
    assert!(reverted_get["planId"].is_null());
    assert_eq!(
        find_cli(&reverted_get["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(
        find_cli(&reverted_get["history"][0])["reducedTasks"],
        json!([])
    );
    assert_eq!(find_cli(&reverted_get["history"][0])["pairs"], 32);

    evaluation_store::tick(&dir, &db, discovered_v1);
    let reverted_restart =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    assert!(reverted_restart["plan"].is_null());
    assert_eq!(
        find_cli(&reverted_restart["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(
        find_cli(&reverted_restart["history"][0])["reducedTasks"],
        json!([])
    );

    let now = Utc::now();
    let mut unit = cli_fixture();
    for i in 0..16 {
        unit.batches
            .push(cli_batch(&unit, cli_rows(i, &qa, &cli_h, &perm_h, &set_h)));
    }
    unit.run(Reason::Records, now).unwrap();
    unit.apply("p", Action::ApproveProfile {}, now).unwrap();
    let current_ok = unit.response();
    assert!(!current_ok["planId"].is_null());
    assert_eq!(find_cli(&current_ok["history"][0])["decision"], "recommend");

    let mut qa_changed = unit.signals.clone();
    qa_changed.qa = Some(digest(&"qa-v2"));
    let qa_view = unit.response_for(Some(&qa_changed), now);
    assert!(qa_view["plan"].is_null());
    assert!(qa_view["planId"].is_null());
    assert_eq!(find_cli(&qa_view["history"][0])["decision"], "insufficient");
    assert_eq!(find_cli(&qa_view["history"][0])["reducedTasks"], json!([]));
    assert_eq!(find_cli(&qa_view["history"][0])["before"]["tokens"], 3200);

    let mut qa_missing = unit.signals.clone();
    qa_missing.qa = None;
    let qa_missing_view = unit.response_for(Some(&qa_missing), now);
    assert!(qa_missing_view["plan"].is_null());
    assert_eq!(
        find_cli(&qa_missing_view["history"][0])["decision"],
        "insufficient"
    );

    let fail_closed = unit.response_for(None, now);
    assert!(fail_closed["plan"].is_null());
    assert_eq!(
        find_cli(&fail_closed["history"][0])["decision"],
        "insufficient"
    );

    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn legacy_unbound_recommendations_project_conservatively_and_non_cli_mode_stays_compatible() {
    #[derive(Serialize)]
    struct LegacySignals {
        skill: String,
        cli: BTreeMap<Provider, String>,
        models: BTreeMap<Provider, Vec<String>>,
        failures: BTreeMap<Provider, String>,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyMetrics {
        passed: usize,
        tokens: Option<u64>,
        elapsed_ms: u64,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacySummary {
        provider: Provider,
        model: String,
        decision: String,
        pairs: usize,
        rounds: usize,
        before: Option<LegacyMetrics>,
        after: Option<LegacyMetrics>,
        reduced_tasks: Vec<score::Task>,
    }
    #[derive(Serialize)]
    struct LegacyRun {
        at: DateTime<Utc>,
        reason: Reason,
        results: Vec<LegacySummary>,
    }
    #[derive(Serialize)]
    #[serde(rename_all = "camelCase")]
    struct LegacyBatch {
        binding: String,
        rows: Vec<Row>,
        seal: String,
    }
    #[derive(Serialize)]
    struct LegacyState {
        revision: u64,
        config: Config,
        previous: Option<Config>,
        signals: LegacySignals,
        pending: Option<Reason>,
        month: String,
        used: u16,
        history: Vec<LegacyRun>,
        plan: Option<Plan>,
        batches: Vec<LegacyBatch>,
    }
    #[derive(Serialize)]
    struct LegacySaved {
        project: String,
        state: LegacyState,
        checksum: String,
    }

    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"LegacyRec","path":dir}))
        .unwrap()
        .0
        .id;
    let now = Utc::now();
    let skill = skill_hash().unwrap();
    let legacy_binding = digest(&(&skill, &BTreeMap::<Provider, String>::new()));
    let mut legacy_batches = Vec::new();
    for i in 0..16 {
        let batch_rows: Vec<Row> = serde_json::from_value(rows(i)).unwrap();
        let seal = digest(&(&legacy_binding, &batch_rows));
        legacy_batches.push(LegacyBatch {
            binding: legacy_binding.clone(),
            rows: batch_rows,
            seal,
        });
    }
    let mut legacy_models = BTreeMap::new();
    legacy_models.insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    let legacy_state = LegacyState {
        revision: 5,
        config: fixture().config,
        previous: Some(Config::default()),
        signals: LegacySignals {
            skill,
            cli: BTreeMap::new(),
            models: legacy_models,
            failures: BTreeMap::new(),
        },
        pending: None,
        month: now.format("%Y-%m").to_string(),
        used: 1,
        history: vec![LegacyRun {
            at: now,
            reason: Reason::Records,
            results: vec![LegacySummary {
                provider: Provider(ProviderId::Claude),
                model: "test-1".into(),
                decision: "recommend".into(),
                pairs: 32,
                rounds: 2,
                before: Some(LegacyMetrics {
                    passed: 32,
                    tokens: Some(1600),
                    elapsed_ms: 6400,
                }),
                after: Some(LegacyMetrics {
                    passed: 32,
                    tokens: Some(3200),
                    elapsed_ms: 6400,
                }),
                reduced_tasks: vec![score::Task::Simple, score::Task::Complex],
            }],
        }],
        plan: None,
        batches: legacy_batches,
    };
    let saved = LegacySaved {
        project: pid.clone(),
        checksum: digest(&(&pid, &legacy_state)),
        state: legacy_state,
    };
    let eval_root = dir.join(evaluation_store::ROOT);
    std::fs::create_dir_all(&eval_root).unwrap();
    std::fs::write(
        eval_root.join(format!("{}.json", digest(&pid))),
        serde_json::to_vec(&saved).unwrap(),
    )
    .unwrap();

    let loaded =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    assert_eq!(loaded["revision"], 5);
    assert_eq!(loaded["pending"], false);
    assert_eq!(
        loaded["history"][0]["results"][0]["decision"],
        "insufficient"
    );
    assert_eq!(
        loaded["history"][0]["results"][0]["reducedTasks"],
        json!([])
    );
    assert_eq!(loaded["history"][0]["results"][0]["pairs"], 32);
    assert_eq!(loaded["history"][0]["results"][0]["rounds"], 2);
    assert_eq!(loaded["history"][0]["results"][0]["before"]["tokens"], 1600);
    assert_eq!(loaded["history"][0]["results"][0]["after"]["tokens"], 3200);
    assert!(loaded["history"][0]["results"][0].get("axis").is_none());
    assert!(loaded["history"][0].get("bindings").is_none());

    let evaluated = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: 5,
            action: Action::Evaluate {},
        }),
        false,
    )
    .unwrap();
    assert_eq!(evaluated["revision"], 6);
    assert_eq!(
        evaluated["history"][0]["results"][0]["decision"],
        "recommend"
    );
    assert_eq!(
        evaluated["history"][0]["results"][0]["reducedTasks"],
        json!(["simple", "complex"])
    );
    assert!(evaluated["history"][0]["results"][0].get("axis").is_none());
    assert!(evaluated["history"][0].get("bindings").is_none());
    assert_eq!(
        evaluated["history"][1]["results"][0]["decision"],
        "insufficient"
    );
    assert_eq!(
        evaluated["history"][1]["results"][0]["reducedTasks"],
        json!([])
    );

    let mut model_changed = Signals::default();
    model_changed
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-2".into()]);
    let model_get = evaluation_store::access(&dir, &db, &pid, model_changed, None, false).unwrap();
    assert_eq!(model_get["revision"], 6);
    assert_eq!(model_get["pending"], false);
    assert_eq!(
        model_get["history"][0]["results"][0]["decision"],
        "insufficient"
    );
    assert_eq!(
        model_get["history"][0]["results"][0]["reducedTasks"],
        json!([])
    );
    assert_eq!(model_get["history"][0]["results"][0]["pairs"], 32);

    let mut cli_changed = Signals::default();
    cli_changed
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v2"));
    cli_changed
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    let cli_get = evaluation_store::access(&dir, &db, &pid, cli_changed, None, false).unwrap();
    assert_eq!(cli_get["revision"], 6);
    assert_eq!(
        cli_get["history"][0]["results"][0]["decision"],
        "insufficient"
    );
    assert_eq!(
        cli_get["history"][0]["results"][0]["reducedTasks"],
        json!([])
    );

    let still_valid =
        evaluation_store::access(&dir, &db, &pid, Signals::default(), None, false).unwrap();
    assert_eq!(
        still_valid["history"][0]["results"][0]["decision"],
        "recommend"
    );
    assert_eq!(
        still_valid["history"][0]["results"][0]["reducedTasks"],
        json!(["simple", "complex"])
    );

    let mut non_cli = fixture();
    for i in 0..16 {
        non_cli.batches.push(batch(&non_cli, rows(i)));
    }
    non_cli.run(Reason::Records, now).unwrap();
    let mut qa_only_changed = non_cli.signals.clone();
    qa_only_changed.qa = Some(digest(&"qa-v2"));
    let qa_unaffected = non_cli.response_for(Some(&qa_only_changed), now);
    assert_eq!(
        qa_unaffected["history"][0]["results"][0]["decision"],
        "recommend"
    );
    assert_eq!(
        qa_unaffected["history"][0]["results"][0]["reducedTasks"],
        json!(["simple", "complex"])
    );

    let restored = evaluation_store::access(
        &dir,
        &db,
        &pid,
        Signals::default(),
        Some(Request {
            revision: 6,
            action: Action::Restore {},
        }),
        false,
    )
    .unwrap();
    assert_eq!(restored["config"]["enabled"], false);
    assert_eq!(restored["pending"], false);
    assert!(restored["plan"].is_null());
    assert_eq!(
        restored["history"][1]["results"][0]["decision"],
        "insufficient"
    );

    std::fs::remove_dir_all(dir).unwrap();
}

fn cli_entry(entry: &Value) -> Value {
    entry["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["axis"] == "cli")
        .cloned()
        .unwrap()
}

fn seeded_cli_state(cli_h: &str, perm_h: &str, set_h: &str, now: DateTime<Utc>) -> State {
    let mut s = cli_fixture();
    s.config.monthly_limit = 40;
    let qa = s.signals.qa.clone().unwrap();
    for i in 0..16 {
        s.batches
            .insert(0, cli_batch(&s, cli_rows(i, &qa, cli_h, perm_h, set_h)));
    }
    s.run(Reason::Records, now).unwrap();
    s
}

fn approve_and_import_cli(
    s: &mut State,
    i: usize,
    qa: &str,
    cli_h: &str,
    perm_h: &str,
    set_h: &str,
    now: DateTime<Utc>,
) -> Outcome<()> {
    s.apply("p", Action::ApproveProfile {}, now)?;
    let plan_id = s.plan.as_ref().unwrap().id.clone();
    s.apply(
        "p",
        Action::Import {
            plan_id,
            rows: serde_json::from_value(cli_rows(i, qa, cli_h, perm_h, set_h)).unwrap(),
        },
        now,
    )
}

#[test]
fn cli_revert_and_qa_revert_durably_retire_batches_and_recommendations() {
    let now = Utc::now();
    let (cli_h, perm_h, set_h) = (digest(&"claude-bin"), digest(&"perm-1"), digest(&"set-1"));

    let mut s = seeded_cli_state(&cli_h, &perm_h, &set_h, now);
    s.apply("p", Action::ApproveProfile {}, now).unwrap();
    let orig = s.signals.clone();
    s.observe(orig.clone());
    assert_eq!(s.cli_epoch, 0);
    assert!(!s.response()["planId"].is_null());
    assert_eq!(
        cli_entry(&s.response()["history"][0])["decision"],
        "recommend"
    );

    let mut changed = orig.clone();
    changed
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v2"));
    s.observe(changed);
    s.observe(orig);
    let reverted = s.response();
    assert!(reverted["plan"].is_null());
    assert_eq!(
        cli_entry(&reverted["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(
        cli_entry(&reverted["history"][0])["reducedTasks"],
        json!([])
    );
    assert_eq!(cli_entry(&reverted["history"][0])["pairs"], 32);
    assert_eq!(cli_entry(&reverted["history"][0])["before"]["tokens"], 3200);
    s.apply("p", Action::Evaluate {}, now).unwrap();
    assert_eq!(
        cli_entry(&s.response()["history"][0])["decision"],
        "unmeasured"
    );
    assert_eq!(cli_entry(&s.response()["history"][0])["pairs"], 0);

    let mut q = seeded_cli_state(&cli_h, &perm_h, &set_h, now);
    let (q1, q2) = (q.signals.qa.clone().unwrap(), digest(&"qa-v2"));
    let sig_q1 = q.signals.clone();
    let mut sig_q2 = sig_q1.clone();
    sig_q2.qa = Some(q2.clone());
    q.observe(sig_q2);
    approve_and_import_cli(&mut q, 16, &q2, &cli_h, &perm_h, &set_h, now).unwrap();
    q.observe(sig_q1);
    assert!(
        q.response()["history"]
            .as_array()
            .unwrap()
            .iter()
            .all(|entry| cli_entry(entry)["decision"] != "recommend")
    );
    q.apply("p", Action::Evaluate {}, now).unwrap();
    assert_eq!(
        cli_entry(&q.response()["history"][0])["decision"],
        "unmeasured"
    );
    assert_eq!(cli_entry(&q.response()["history"][0])["pairs"], 0);
    assert_eq!(
        approve_and_import_cli(&mut q, 0, &q1, &cli_h, &perm_h, &set_h, now),
        Err("invalid_evidence")
    );
    q.plan = None;
    approve_and_import_cli(&mut q, 17, &q1, &cli_h, &perm_h, &set_h, now).unwrap();
    assert_eq!(
        cli_entry(&q.response()["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(cli_entry(&q.response()["history"][0])["pairs"], 2);
}

#[test]
fn project_settings_binding_masks_stale_cli_and_retires_across_paths() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"Settings","path":dir}))
        .unwrap()
        .0
        .id;
    let (qa, cli_h, perm_h, set_h) = (
        qa_hash().unwrap(),
        digest(&"claude-bin-v1"),
        digest(&"perm-1"),
        digest(&"set-1"),
    );
    let mut discovered = Signals::default();
    discovered
        .cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v1"));
    discovered
        .models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    let req = |revision, action, sig: Signals| {
        evaluation_store::access(
            &dir,
            &db,
            &pid,
            sig,
            Some(Request { revision, action }),
            false,
        )
    };
    let get = |sig: Signals| evaluation_store::access(&dir, &db, &pid, sig, None, false).unwrap();
    let patch_project = |patch: Value| {
        let before = evaluation_store::snapshot_project_settings(&dir, &db, &pid);
        db.update_project(&pid, &patch).unwrap();
        evaluation_store::notify_project_settings_changed(&dir, &db, &pid, before);
    };
    let mutate_settings_file = |content: Option<Value>| {
        let before = evaluation_store::snapshot_tracked_settings(&dir, &db);
        let settings_file = dir.join("settings.json");
        match content {
            Some(val) => std::fs::write(&settings_file, val.to_string()).unwrap(),
            None => std::fs::remove_file(&settings_file).unwrap(),
        }
        evaluation_store::notify_settings_changed(&dir, &db, &before);
    };

    let cfg = Config {
        monthly_limit: 50,
        ..fixture().config
    };
    let mut rev = req(0, Action::Save { config: cfg }, discovered.clone()).unwrap()["revision"]
        .as_u64()
        .unwrap();
    let legacy_plan = req(rev, Action::Approve {}, discovered.clone()).unwrap();
    rev = legacy_plan["revision"].as_u64().unwrap();
    let legacy_id = legacy_plan["planId"].as_str().unwrap().to_owned();
    db.update_project(&pid, &json!({"noCommentPolicy": true}))
        .unwrap();
    assert_eq!(get(discovered.clone())["planId"], legacy_id);
    rev = req(
        rev,
        Action::Import {
            plan_id: legacy_id,
            rows: serde_json::from_value(rows(0)).unwrap(),
        },
        discovered.clone(),
    )
    .unwrap()["revision"]
        .as_u64()
        .unwrap();

    for i in 0..16 {
        let ap = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
        rev = ap["revision"].as_u64().unwrap();
        rev = req(
            rev,
            Action::Import {
                plan_id: ap["planId"].as_str().unwrap().into(),
                rows: serde_json::from_value(cli_rows(i, &qa, &cli_h, &perm_h, &set_h)).unwrap(),
            },
            discovered.clone(),
        )
        .unwrap()["revision"]
            .as_u64()
            .unwrap();
    }
    let open = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
    rev = open["revision"].as_u64().unwrap();
    let open_id = open["planId"].as_str().unwrap().to_owned();

    patch_project(json!({"name": "Renamed"}));
    assert_eq!(get(discovered.clone())["revision"], rev);
    assert_eq!(get(discovered.clone())["planId"], open_id);
    assert_eq!(
        cli_entry(&get(discovered.clone())["history"][0])["decision"],
        "recommend"
    );

    db.update_project(&pid, &json!({"autonomy": "read_only"}))
        .unwrap();
    let stale = get(discovered.clone());
    rev += 1;
    assert_eq!(stale["revision"], rev);
    assert!(stale["plan"].is_null() && stale["planId"].is_null());
    assert_eq!(cli_entry(&stale["history"][0])["decision"], "insufficient");
    assert_eq!(cli_entry(&stale["history"][0])["reducedTasks"], json!([]));
    assert_eq!(cli_entry(&stale["history"][0])["pairs"], 32);
    assert_eq!(cli_entry(&stale["history"][0])["before"]["tokens"], 3200);
    assert_eq!(
        req(
            rev,
            Action::Import {
                plan_id: open_id.clone(),
                rows: serde_json::from_value(cli_rows(16, &qa, &cli_h, &perm_h, &set_h)).unwrap(),
            },
            discovered.clone(),
        ),
        Err("plan_required")
    );

    let import_drift_plan = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
    let import_drift_rev = import_drift_plan["revision"].as_u64().unwrap();
    let import_drift_id = import_drift_plan["planId"].as_str().unwrap().to_owned();
    db.update_project(&pid, &json!({"defaultEffort": "high"}))
        .unwrap();
    assert_eq!(
        req(
            import_drift_rev,
            Action::Import {
                plan_id: import_drift_id,
                rows: serde_json::from_value(cli_rows(16, &qa, &cli_h, &perm_h, &set_h)).unwrap(),
            },
            discovered.clone(),
        ),
        Err("stale_plan")
    );
    db.update_project(&pid, &json!({"defaultEffort": Value::Null}))
        .unwrap();
    let after_stale_plan = get(discovered.clone());
    assert!(after_stale_plan["revision"].as_u64().unwrap() > import_drift_rev);
    assert!(after_stale_plan["plan"].is_null());

    db.update_project(&pid, &json!({"autonomy": Value::Null}))
        .unwrap();
    mutate_settings_file(Some(json!({"autonomy": {"ownerCap": "read_only"}})));
    assert!(get(discovered.clone())["plan"].is_null());
    assert_eq!(
        cli_entry(&get(discovered.clone())["history"][0])["decision"],
        "insufficient"
    );
    mutate_settings_file(None);
    let after_revert = get(discovered.clone());
    rev = after_revert["revision"].as_u64().unwrap();
    assert!(after_revert["plan"].is_null() && after_revert["planId"].is_null());
    assert_eq!(
        cli_entry(&after_revert["history"][0])["decision"],
        "insufficient"
    );

    let skills_plan = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
    let skills_rev = skills_plan["revision"].as_u64().unwrap();
    assert!(!skills_plan["planId"].is_null());
    mutate_settings_file(Some(json!({"skills": {"autoLoad": false}})));
    assert!(get(discovered.clone())["plan"].is_null());
    mutate_settings_file(Some(json!({"skills": {"autoLoad": true}})));
    let after_skills_revert = get(discovered.clone());
    rev = after_skills_revert["revision"].as_u64().unwrap();
    assert!(rev > skills_rev);
    assert!(after_skills_revert["plan"].is_null());

    let ci_plan = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
    let ci_rev = ci_plan["revision"].as_u64().unwrap();
    assert!(!ci_plan["planId"].is_null());
    patch_project(json!({"agentCiEnv": false}));
    assert!(get(discovered.clone())["plan"].is_null());
    patch_project(json!({"agentCiEnv": true}));
    let after_ci_revert = get(discovered.clone());
    assert!(after_ci_revert["revision"].as_u64().unwrap() > ci_rev);
    assert!(after_ci_revert["plan"].is_null());

    db.create_session(
        &json!({"projectId":pid,"title":"Busy","provider":"claude"}),
        af_desk_db::UsageInitiatorKind::Unknown,
    )
    .unwrap();
    db.update_project(&pid, &json!({"autonomy": "read_only"}))
        .unwrap();
    evaluation_store::tick(&dir, &db, discovered.clone());
    db.update_project(&pid, &json!({"autonomy": Value::Null}))
        .unwrap();
    let after_tick = get(Signals::default());
    rev = after_tick["revision"].as_u64().unwrap();
    assert!(after_tick["plan"].is_null());
    assert_eq!(
        cli_entry(&after_tick["history"][0])["decision"],
        "insufficient"
    );
    assert_eq!(after_tick["used"], 17);

    rev = req(
        rev,
        Action::Save {
            config: Config::default(),
        },
        discovered.clone(),
    )
    .unwrap()["revision"]
        .as_u64()
        .unwrap();
    rev = req(rev, Action::Restore {}, Signals::default()).unwrap()["revision"]
        .as_u64()
        .unwrap();
    assert_eq!(
        cli_entry(&get(Signals::default())["history"][0])["decision"],
        "insufficient"
    );
    let evaluated = req(rev, Action::Evaluate {}, discovered.clone()).unwrap();
    rev = evaluated["revision"].as_u64().unwrap();
    assert_eq!(
        cli_entry(&evaluated["history"][0])["decision"],
        "unmeasured"
    );
    assert_eq!(cli_entry(&evaluated["history"][0])["pairs"], 0);
    assert_eq!(evaluated["used"], 18);

    let fresh = req(rev, Action::ApproveProfile {}, discovered.clone()).unwrap();
    assert_eq!(
        req(
            fresh["revision"].as_u64().unwrap(),
            Action::Import {
                plan_id: fresh["planId"].as_str().unwrap().into(),
                rows: serde_json::from_value(cli_rows(0, &qa, &cli_h, &perm_h, &set_h)).unwrap(),
            },
            discovered,
        ),
        Err("invalid_evidence")
    );
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn cli_qa_hash_mismatch_closes_older_same_binding_batches() {
    let s = cli_fixture();
    let (q1, q2) = (s.signals.qa.clone().unwrap(), digest(&"qa-v2"));
    let (cli_h, perm_h, set_h) = (digest(&"claude-bin"), digest(&"perm-1"), digest(&"set-1"));
    let binding = s.signals.cli_binding(s.cli_epoch);
    let make_batch = |idx, qa: &str| {
        Batch::new_for_axis(
            binding.clone(),
            Some(Axis::Cli),
            serde_json::from_value(cli_rows(idx, qa, &cli_h, &perm_h, &set_h)).unwrap(),
        )
    };
    let batches = vec![make_batch(1, &q1), make_batch(2, &q2), make_batch(0, &q1)];
    let results = score::evaluate(
        &s.config.providers,
        &s.signals.models,
        &batches,
        Bindings {
            skill: &s.signals.binding(),
            cli: &binding,
            qa: Some(&q1),
        },
    );
    let cli = serde_json::to_value(results.iter().find(|r| r.is_cli()).unwrap()).unwrap();
    assert_eq!(cli["decision"], "insufficient");
    assert_eq!(cli["pairs"], 2);

    let closed_all = vec![make_batch(2, &q2), make_batch(0, &q1)];
    let closed_results = score::evaluate(
        &s.config.providers,
        &s.signals.models,
        &closed_all,
        Bindings {
            skill: &s.signals.binding(),
            cli: &binding,
            qa: Some(&q1),
        },
    );
    let closed_cli =
        serde_json::to_value(closed_results.iter().find(|r| r.is_cli()).unwrap()).unwrap();
    assert_eq!(closed_cli["decision"], "unmeasured");
    assert_eq!(closed_cli["pairs"], 0);
}

#[test]
fn get_drift_preserves_failures_and_respects_read_only_mode() {
    let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
    std::fs::create_dir(&dir).unwrap();
    let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).unwrap();
    let pid = db
        .create_project(&json!({"name":"GetGuard","path":dir}))
        .unwrap()
        .0
        .id;
    let (sess, _) = db
        .create_session(
            &json!({"projectId":pid,"title":"Fail","provider":"claude"}),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .unwrap();
    use af_desk_db::write_sessions::TurnOrigin;
    for i in 0..2 {
        let t = db
            .append_session_turn_message(
                &sess.id,
                "messages",
                &json!({"text": format!("p-{i}")}),
                TurnOrigin::Host,
            )
            .unwrap();
        db.fail_session_turn(
            &sess.id,
            t["threadId"].as_str().unwrap(),
            t["turnId"].as_str().unwrap(),
            "turn_timeout",
            "timeout",
            None,
        )
        .unwrap();
    }
    let mut v1 = Signals::default();
    v1.cli
        .insert(Provider(ProviderId::Claude), digest(&"cli-v1"));
    v1.models
        .insert(Provider(ProviderId::Claude), vec!["test-1".into()]);
    let mut v2 = v1.clone();
    v2.models
        .insert(Provider(ProviderId::Claude), vec!["test-2".into()]);

    let saved = evaluation_store::access(
        &dir,
        &db,
        &pid,
        v1.clone(),
        Some(Request {
            revision: 0,
            action: Action::Save {
                config: fixture().config,
            },
        }),
        false,
    )
    .unwrap();
    let approved = evaluation_store::access(
        &dir,
        &db,
        &pid,
        v1.clone(),
        Some(Request {
            revision: saved["revision"].as_u64().unwrap(),
            action: Action::ApproveProfile {},
        }),
        false,
    )
    .unwrap();
    let rev = approved["revision"].as_u64().unwrap();
    let plan_id = approved["planId"].as_str().unwrap().to_owned();

    let masked = evaluation_store::access_for_mode(
        &dir,
        &db,
        &pid,
        v2.clone(),
        evaluation_store::AccessMode::Read {
            persist_drift: false,
        },
    )
    .unwrap();
    assert_eq!(masked["revision"], rev);
    assert!(masked["plan"].is_null());
    let still_open = evaluation_store::access_for_mode(
        &dir,
        &db,
        &pid,
        v1.clone(),
        evaluation_store::AccessMode::Read {
            persist_drift: false,
        },
    )
    .unwrap();
    assert_eq!(still_open["revision"], rev);
    assert_eq!(still_open["planId"], plan_id);

    let retired = evaluation_store::access_for_mode(
        &dir,
        &db,
        &pid,
        v2,
        evaluation_store::AccessMode::Read {
            persist_drift: true,
        },
    )
    .unwrap();
    assert_eq!(retired["revision"], rev + 1);
    assert!(retired["plan"].is_null());
    let no_revival = evaluation_store::access_for_mode(
        &dir,
        &db,
        &pid,
        v1,
        evaluation_store::AccessMode::Read {
            persist_drift: true,
        },
    )
    .unwrap();
    assert_eq!(no_revival["revision"], rev + 1);
    assert!(no_revival["plan"].is_null());

    let raw_files: Vec<_> = std::fs::read_dir(dir.join(evaluation_store::ROOT))
        .unwrap()
        .collect();
    assert_eq!(raw_files.len(), 1);
    let saved_json: Value =
        serde_json::from_slice(&std::fs::read(raw_files[0].as_ref().unwrap().path()).unwrap())
            .unwrap();
    assert!(
        saved_json["state"]["signals"]["failures"]
            .get("claude")
            .is_some()
    );
    std::fs::remove_dir_all(dir).unwrap();
}
