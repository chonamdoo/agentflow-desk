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
    let cli = s.signals.cli_binding();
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
        s.signals.cli_binding(),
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

    for i in 1..8 {
        s.batches
            .push(cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_a, &set_h)));
    }
    for i in 8..16 {
        s.batches
            .push(cli_batch(&s, cli_rows(i, &qa, &cli_h, &perm_b, &set_h)));
    }
    let split_results = scores(&s);
    let cli_groups: Vec<_> = split_results
        .as_array()
        .unwrap()
        .iter()
        .filter(|entry| entry["axis"] == "cli")
        .collect();
    assert_eq!(cli_groups.len(), 2);
    assert!(cli_groups.iter().all(|g| g["decision"] == "insufficient"));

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
