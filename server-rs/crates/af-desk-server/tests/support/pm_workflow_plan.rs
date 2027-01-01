use super::workflow_start::{
    AD_FLOW, FIXED_REQUEST, commit_flows, expected_start, pm_calls, stored_slices,
    workflow_fixture, write_flow, write_kit, write_team_yaml,
};
use super::*;

fn slice(name: &str, workflow: Option<&str>) -> Value {
    let mut slice = json!({
        "ref": name,
        "task": format!("Update module {name}"),
        "ownedPaths": [format!("src/{name}.rs")],
        "acceptanceCommand": "cargo test",
        "provider": "claude",
        "model": "claude-sonnet-4-5",
    });
    if let Some(workflow) = workflow {
        slice["composition"] = json!(workflow);
    }
    slice
}

fn expected_plan_start(fx: &Fx, slice_id: &str, name: &str, workflow: Option<&str>) -> String {
    expected_start(fx, slice_id, workflow)
        .replace(FIXED_REQUEST, slice_id)
        .replace("implement the change", &format!("Update module {name}"))
}

struct Plan {
    path: String,
    sha: String,
}

async fn propose(fx: &Fx, seeded: &Seeded, slices: &[Value]) -> Plan {
    let head = git(&fx.sub("alpha"), &["rev-parse", "HEAD"]);
    let record = pm_calls(
        fx,
        seeded,
        "plan the changes",
        json!([["plan", "plan_slices", {"baseOid": head, "slices": slices}]]),
    )
    .await;
    let plan = assert_ok_envelope(pm_entry(&record, "plan"), "afdesk.pm-plan-slices/1");
    assert_eq!(
        plan["accepted"].as_array().expect("accepted").len(),
        slices.len(),
        "{plan}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    Plan {
        path: format!(
            "/api/projects/{}/swarm/batches/{}",
            seeded.project_id,
            plan["plan_id"].as_str().expect("plan id")
        ),
        sha: plan["plan_sha"].as_str().expect("plan sha").to_string(),
    }
}

async fn proposed_slices(fx: &Fx, seeded: &Seeded) -> Vec<Value> {
    let (status, pending) = fx
        .api(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{pending}");
    let batches = pending["batches"].as_array().expect("batches");
    assert_eq!(batches.len(), 1, "{pending}");
    batches[0]["slices"].as_array().expect("slices").clone()
}

async fn decide(fx: &Fx, plan: &Plan) -> (StatusCode, Value) {
    approve_with(
        fx,
        plan,
        json!({"planSha": plan.sha, "compositionsShown": true}),
    )
    .await
}

async fn decide_from_an_old_app(fx: &Fx, plan: &Plan) -> (StatusCode, Value) {
    approve_with(fx, plan, json!({"planSha": plan.sha})).await
}

async fn approve_with(fx: &Fx, plan: &Plan, body: Value) -> (StatusCode, Value) {
    fx.api(Method::POST, &format!("{}/approve", plan.path), Some(body))
        .await
}

async fn revise(fx: &Fx, plan: &Plan, slices: &[Value]) -> (StatusCode, Value) {
    fx.api(
        Method::PATCH,
        &plan.path,
        Some(json!({"planSha": plan.sha, "slices": slices})),
    )
    .await
}

async fn retry_b(fx: &Fx, plan: &Plan) -> (StatusCode, Value) {
    fx.api(
        Method::POST,
        &format!("{}/retry", plan.path),
        Some(json!({"planSha": plan.sha, "sliceRefs": ["b"]})),
    )
    .await
}

async fn listed_workflow(fx: &Fx, seeded: &Seeded, selector: &str) -> Value {
    let (status, list) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list}");
    let item = ["builtins", "customs"]
        .into_iter()
        .flat_map(|group| list[group].as_array().expect("workflows"))
        .find(|item| item["selector"] == selector)
        .unwrap_or_else(|| panic!("missing workflow {selector}: {list}"));
    json!({
        "selector": selector,
        "label": item["label"],
        "disposition": item["disposition"],
        "sha256": item["sha256"],
    })
}

async fn check_planned_workflows_reach_the_start(provider: &str) {
    let (fx, seeded) = workflow_fixture("wf-plan", provider).await;
    let mut built_in = slice("b", Some("bugfix"));
    built_in["provider"] = json!("codex");
    built_in["model"] = json!("gpt-5.2-codex");
    let plan = propose(
        &fx,
        &seeded,
        &[
            slice("a", Some(AD_FLOW)),
            built_in,
            slice("c", Some("core-stage1")),
        ],
    )
    .await;

    let shown = proposed_slices(&fx, &seeded).await;
    let own = listed_workflow(&fx, &seeded, AD_FLOW).await;
    let read_by_the_screens: Value = serde_json::from_str(include_str!(
        "../../../../../design/fixtures/pm-plan-workflow.json"
    ))
    .expect("shared fixture");
    assert_eq!(own, read_by_the_screens);
    assert_eq!(shown[0]["composition"], own);
    assert_eq!(
        shown[1]["composition"],
        listed_workflow(&fx, &seeded, "bugfix").await
    );
    let core = listed_workflow(&fx, &seeded, "core-stage1").await;
    assert_eq!(shown[2]["composition"], core);
    let (status, detail) = fx.api(Method::GET, &plan.path, None).await;
    assert_eq!(status, StatusCode::OK, "{detail}");
    assert_eq!(detail["slices"][0]["composition"], own);
    assert_eq!(detail["slices"][2]["composition"], core);

    let (status, result) = decide(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert!(result.get("dispatchError").is_none(), "{result}");
    let ids: Vec<&str> = result["slices"]
        .as_array()
        .expect("slices")
        .iter()
        .map(|slice| slice["sliceId"].as_str().expect("slice id"))
        .collect();
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 3, "{starts:?}");
    let start_of = |name: &str| {
        starts
            .iter()
            .find(|line| line.ends_with(&format!("Update module {name}")))
            .unwrap_or_else(|| panic!("no start for {name}: {starts:?}"))
    };
    let id_in = |line: &str| {
        ids.iter()
            .find(|id| line.contains(&format!("--origin card:{id} ")))
            .unwrap_or_else(|| panic!("unknown slice: {line}"))
            .to_string()
    };
    let own_start = start_of("a");
    assert_eq!(
        *own_start,
        expected_plan_start(&fx, &id_in(own_start), "a", Some(AD_FLOW))
    );
    let built_in_start = start_of("b");
    assert!(
        built_in_start.contains("--provider codex --composition bugfix"),
        "{built_in_start}"
    );
    let core_start = start_of("c");
    assert_eq!(
        *core_start,
        expected_plan_start(&fx, &id_in(core_start), "c", Some("core-stage1"))
    );
}

#[tokio::test]
async fn claude_pm_plan_starts_each_change_with_its_workflow() {
    check_planned_workflows_reach_the_start("claude").await;
}

#[tokio::test]
async fn codex_pm_plan_starts_each_change_with_its_workflow() {
    check_planned_workflows_reach_the_start("codex").await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn agy_pm_plan_starts_each_change_with_its_workflow() {
    check_planned_workflows_reach_the_start("agy").await;
}

#[tokio::test]
async fn plan_without_a_workflow_keeps_its_bytes_and_its_sha() {
    let (fx, seeded) = workflow_fixture("wf-plan-none", "claude").await;
    write_team_yaml(
        &fx.sub("alpha"),
        "schema: 1\ncomposition:\n  id: bugfix\n  version: 1\n",
    );
    commit_flows(&fx.sub("alpha"));
    let head = git(&fx.sub("alpha"), &["rev-parse", "HEAD"]);
    let body_before = |model: &str| {
        let stored = |name: &str, model: &str| {
            json!({
                "ref": name,
                "task": format!("Update module {name}"),
                "ownedPaths": [format!("src/{name}.rs")],
                "acceptanceCommand": "cargo test",
                "provider": "claude",
                "model": model,
                "effort": null,
            })
        };
        json!({
            "baseOid": head,
            "slices": [stored("a", model), stored("b", "claude-sonnet-4-5")],
        })
        .to_string()
    };
    let mut plan = propose(&fx, &seeded, &[slice("a", None), slice("b", None)]).await;
    assert_eq!(
        plan.sha,
        af_redact::sha256_hex(body_before("claude-sonnet-4-5").as_bytes())
    );

    let mut other_model = slice("a", None);
    other_model["model"] = json!("claude-opus-4-6");
    let (status, revised) = revise(&fx, &plan, &[other_model, slice("b", None)]).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    assert_eq!(
        revised["planSha"],
        af_redact::sha256_hex(body_before("claude-opus-4-6").as_bytes())
    );
    plan.sha = revised["planSha"].as_str().expect("sha").to_string();

    let (status, result) = decide_from_an_old_app(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(
        starts.iter().all(|line| !line.contains("--composition")),
        "{starts:?}"
    );
}

#[tokio::test]
async fn plan_with_a_workflow_waits_for_an_app_that_shows_it() {
    let (fx, seeded) = workflow_fixture("wf-plan-shown", "claude").await;
    write_team_yaml(
        &fx.sub("alpha"),
        "schema: 1\ncomposition:\n  id: bugfix\n  version: 1\n",
    );
    commit_flows(&fx.sub("alpha"));
    let changes = [slice("a", None), slice("b", Some("bugfix"))];
    let rejected = propose(&fx, &seeded, &changes).await;
    let (status, result) = fx
        .api(
            Method::POST,
            &format!("{}/reject", rejected.path),
            Some(json!({"planSha": rejected.sha})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{result}");

    let mut plan = propose(&fx, &seeded, &changes).await;
    for answer in [
        decide_from_an_old_app(&fx, &plan).await,
        approve_with(
            &fx,
            &plan,
            json!({"planSha": plan.sha, "compositionsShown": false}),
        )
        .await,
    ] {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        assert_eq!(
            answer.1["error"]["code"], "composition_not_shown",
            "{}",
            answer.1
        );
        let shown_by_an_old_page = answer.1["error"]["message"].as_str().expect("message");
        assert!(
            shown_by_an_old_page.contains("새로고침"),
            "{shown_by_an_old_page}"
        );
        assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
        assert_eq!(proposed_slices(&fx, &seeded).await.len(), 2);
    }

    let mut cleared = slice("b", None);
    cleared["composition"] = Value::Null;
    let (status, revised) = revise(&fx, &plan, &[slice("a", None), cleared]).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    plan.sha = revised["planSha"].as_str().expect("sha").to_string();
    let (status, result) = decide_from_an_old_app(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(fx.af_start_lines().len(), 2, "{:?}", fx.af_start_lines());
}

#[tokio::test]
async fn workflow_changed_after_the_plan_starts_nothing_until_it_is_chosen_again() {
    let (fx, seeded) = workflow_fixture("wf-plan-changed", "claude").await;
    let alpha = fx.sub("alpha");
    let flow_file = alpha.join(AD_FLOW);
    let mut plan = propose(
        &fx,
        &seeded,
        &[slice("a", Some(AD_FLOW)), slice("b", Some("bugfix"))],
    )
    .await;
    let refused = |answer: &(StatusCode, Value), code: &str| {
        assert_eq!(answer.0, StatusCode::CONFLICT, "{}", answer.1);
        assert_eq!(answer.1["error"]["code"], code, "{}", answer.1);
        assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    };

    write_flow(&alpha, "ad-copy", "broken: yes\n");
    refused(&decide(&fx, &plan).await, "composition_changed");
    fs::remove_file(&flow_file).expect("remove flow");
    refused(&decide(&fx, &plan).await, "composition_changed");
    write_flow(&alpha, "ad-copy", "id: ad-copy\n");
    write_kit(&alpha, &["afdesk/1", "afdesk/4"]);
    refused(&decide(&fx, &plan).await, "composition_invalid");
    write_kit(&alpha, &["afdesk/1", "afdesk/5"]);

    write_flow(&alpha, "ad-copy", "id: ad-copy\nnew: step\n");
    let (status, kept) = revise(&fx, &plan, &[slice("a", None), slice("b", Some("bugfix"))]).await;
    assert_eq!(status, StatusCode::OK, "{kept}");
    assert_eq!(kept["planSha"], plan.sha, "leaving the field out keeps it");
    refused(&decide(&fx, &plan).await, "composition_changed");

    let (status, chosen) = revise(
        &fx,
        &plan,
        &[slice("a", Some(AD_FLOW)), slice("b", Some("bugfix"))],
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{chosen}");
    assert_ne!(chosen["planSha"], plan.sha);
    assert_eq!(
        chosen["slices"][0]["composition"]["sha256"],
        af_redact::sha256_hex(b"id: ad-copy\nnew: step\n")
    );
    refused(&decide(&fx, &plan).await, "plan_sha_mismatch");
    plan.sha = chosen["planSha"].as_str().expect("sha").to_string();
    let (status, result) = decide(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(
        starts
            .iter()
            .any(|line| line.contains(&format!("--composition {AD_FLOW}"))),
        "{starts:?}"
    );
}

#[tokio::test]
async fn person_changes_or_clears_the_workflow_before_approval() {
    let (fx, seeded) = workflow_fixture("wf-plan-patch", "claude").await;
    let alpha = fx.sub("alpha");
    write_flow(&alpha, "too-many", "broken: yes\n");
    commit_flows(&alpha);
    let mut plan = propose(
        &fx,
        &seeded,
        &[slice("a", Some(AD_FLOW)), slice("b", Some("bugfix"))],
    )
    .await;
    for (selector, code) in [
        ("nope", "composition_not_found"),
        ("", "composition_not_found"),
        (
            ".agent-flow/compositions/too-many.yaml",
            "composition_invalid",
        ),
        ("parallel", "composition_needs_managed"),
    ] {
        let (status, refused) = revise(
            &fx,
            &plan,
            &[slice("a", Some(selector)), slice("b", Some("bugfix"))],
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{selector}: {refused}");
        assert_eq!(refused["error"]["code"], code, "{selector}: {refused}");
    }
    let shown = proposed_slices(&fx, &seeded).await;
    assert_eq!(shown[0]["composition"]["selector"], AD_FLOW);

    let mut cleared = slice("a", None);
    cleared["composition"] = Value::Null;
    let changes = [cleared, slice("b", Some("bugfix"))];
    let (status, refused) = revise(&fx, &plan, &changes).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        refused["error"]["code"], "composition_required",
        "{refused}"
    );
    write_team_yaml(
        &alpha,
        "schema: 1\ncomposition:\n  id: bugfix\n  version: 1\n",
    );
    let (status, revised) = revise(&fx, &plan, &changes).await;
    assert_eq!(status, StatusCode::OK, "{revised}");
    let shown = proposed_slices(&fx, &seeded).await;
    assert!(shown[0].get("composition").is_none(), "{}", shown[0]);
    assert_eq!(
        shown[1]["composition"],
        listed_workflow(&fx, &seeded, "bugfix").await
    );
    plan.sha = revised["planSha"].as_str().expect("sha").to_string();
    let (status, result) = decide(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    for line in starts {
        assert_eq!(
            line.contains("--composition bugfix"),
            line.ends_with("Update module b"),
            "{line}"
        );
        assert!(!line.contains(AD_FLOW), "{line}");
    }
}

#[tokio::test]
async fn workflow_changed_between_two_starts_stops_the_second_and_its_retry() {
    let (fx, seeded) = workflow_fixture("wf-plan-race", "claude").await;
    let flow_file = fx.sub("alpha").join(AD_FLOW);
    let plan = propose(
        &fx,
        &seeded,
        &[slice("a", Some("bugfix")), slice("b", Some(AD_FLOW))],
    )
    .await;
    fs::write(fx.sub("flow-to-change"), flow_file.display().to_string()).expect("flow path");
    fs::write(fx.sub("change-flow-on-start"), "id: ad-copy\nnew: step\n").expect("new flow");

    let (status, result) = decide(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{result}");
    assert_eq!(
        result["dispatchError"]["code"], "composition_changed",
        "{result}"
    );
    assert_eq!(result["slices"][0]["state"], "submitted", "{result}");
    assert_eq!(result["slices"][1]["state"], "withdrawn", "{result}");
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
    let slices_before = stored_slices(&fx, &seeded);

    let (status, refused) = retry_b(&fx, &plan).await;
    assert_eq!(status, StatusCode::CONFLICT, "{refused}");
    assert_eq!(refused["error"]["code"], "composition_changed", "{refused}");
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), slices_before);

    fs::write(&flow_file, "id: ad-copy\n").expect("restore flow");
    let worktree = fx.sub("wt").display().to_string();
    git(
        &fx.sub("alpha"),
        &["worktree", "add", "-q", "--detach", &worktree],
    );
    let board_file = fx.sub("board-all.json");
    let mut board: Value =
        serde_json::from_str(&fs::read_to_string(&board_file).expect("board")).expect("board json");
    assert_eq!(board["projects"][0]["id"], seeded.project_id, "{board}");
    board["projects"][0]["runs"]
        .as_array_mut()
        .expect("runs")
        .push(json!({
            "run": "af-run-pm-1",
            "desired": "live",
            "card_state": "WORKING",
            "waiting": {"kind": "none"},
            "worktree": worktree,
        }));
    fs::write(&board_file, board.to_string()).expect("running task on the board");
    let (status, retried) = retry_b(&fx, &plan).await;
    assert_eq!(status, StatusCode::OK, "{retried}");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    let slice_id = retried["retried"][0]["sliceId"].as_str().expect("slice id");
    assert_eq!(
        starts[1],
        expected_plan_start(&fx, slice_id, "b", Some(AD_FLOW))
    );
}
