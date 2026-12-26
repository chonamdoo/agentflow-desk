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

fn result(s: &State) -> Value {
    json!(score::evaluate(
        &s.config.providers,
        &s.signals.models,
        &s.batches,
        &s.signals.binding()
    ))[0]
        .clone()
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
        let scores = json!(score::evaluate(
            &s.config.providers,
            &s.signals.models,
            &s.batches,
            &s.signals.binding()
        ));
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
    assert!(!batch(&s, json!([])).valid(&s.config, &[]));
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
        assert!(!batch(&s, v).valid(&s.config, &[]), "{field}");
    }
    assert!(!batch(&s, rows(0)).valid(&s.config, &[batch(&s, rows(0))]));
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
        assert!(b.valid(&s.config, &s.batches));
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
    let results = json!(score::evaluate(
        &s.config.providers,
        &s.signals.models,
        &s.batches,
        &s.signals.binding()
    ));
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
    assert!(!batch(&s, pre).valid(&s.config, &[]));
    let mut partial = valid.clone();
    partial[1].as_object_mut().unwrap().remove("mcp");
    assert!(!batch(&s, partial).valid(&s.config, &[]));
    for field in ["skillId", "skillHash"] {
        let mut changed = valid.clone();
        changed[1]["mcp"][field] = json!("..");
        assert!(!batch(&s, changed).valid(&s.config, &[]));
    }
    let mut mixed = valid.clone();
    mixed[1]["mcp"]["skillHash"] = json!(digest(&"other"));
    assert!(!batch(&s, mixed).valid(&s.config, &[]));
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
        assert!(b.valid(&s.config, &[]), "{}", provider.id());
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
            assert!(!mismatched.valid(&s.config, &[]), "{}", provider.id());
        }
        assert!(
            serde_json::from_value::<Vec<Row>>(make_rows("newcli", 2)).is_err(),
            "{}",
            provider.id()
        );
    }
}
