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
