use super::*;

pub(super) const AD_FLOW: &str = ".agent-flow/compositions/ad-copy.yaml";
pub(super) const FIXED_REQUEST: &str = "0190a1b2-c3d4-7e5f-8a9b-000000001234";

const WORKFLOW_AF: &str = r#"#!/bin/sh
set -eu
if [ "${1:-}" = decl ]; then
  if grep -q '^broken' "$4"; then
    printf '%s\n' '{"ok":false,"errors":[{"code":"V14","message":"rounds_max 11 is outside 1..10"}]}'
    exit 1
  fi
  if grep -q '^fans_out' "$4"; then
    printf '%s\n' '{"ok":true,"expanded":{"nodes":[{"name":"split","kind":"fan_out"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}'
    exit 0
  fi
  printf '%s\n' '{"ok":true,"expanded":{"nodes":[{"name":"work","kind":"agent_step"},{"name":"done","kind":"done","params":{"disposition":"pr"}}],"edges":[]},"errors":[]}'
  exit 0
fi
if [ "${1:-}" = --version ]; then
  printf '%s\n' 'af 2.5.0'
  exit 0
fi
if [ "${1:-}" = start ] && [ -f "__ROOT__/change-flow-on-start" ]; then
  mv "__ROOT__/change-flow-on-start" "$(cat "__ROOT__/flow-to-change")"
fi
if [ "${1:-}" = capabilities ] && [ -f "__ROOT__/stage-models" ]; then
  printf '{"schema":1,"version":"2.5.0","capabilities":{"stage_models":{"supported":true,"syntax":"%s"}}}\n' "$(cat "__ROOT__/stage-models")"
  exit 0
fi
exec "__ROOT__/fake-af-base.sh" "$@"
"#;

pub(super) fn write_flow(project: &Path, id: &str, yaml: &str) {
    let dir = project.join(".agent-flow").join("compositions");
    fs::create_dir_all(&dir).expect("flow dir");
    fs::write(dir.join(format!("{id}.yaml")), yaml).expect("flow file");
}

pub(super) fn commit_flows(project: &Path) {
    git(project, &["add", "-A"]);
    git(project, &["commit", "-q", "-m", "workflows"]);
}

pub(super) fn write_kit(project: &Path, capabilities: &[&str]) {
    let dir = project.join(".git/agent-flow/kit");
    fs::create_dir_all(&dir).expect("kit dir");
    fs::write(
        dir.join("kit.json"),
        json!({"kit": {"version": "2.5.0", "capabilities": capabilities}}).to_string(),
    )
    .expect("kit");
}

pub(super) async fn workflow_fixture(tag: &str, provider: &str) -> (Fx, Seeded) {
    let sandbox = [("AFDESK_AGY_PM_SANDBOX", "1")];
    let fx = Fx::start(tag, if provider == "agy" { &sandbox } else { &[] }).await;
    let seeded = fx.seed_provider(provider).await;
    fs::rename(fx.sub("fake-af.sh"), fx.sub("fake-af-base.sh")).expect("base af");
    write_exec(
        &fx.sub("fake-af.sh"),
        &WORKFLOW_AF.replace("__ROOT__", &fx.root.display().to_string()),
    );
    write_kit(&fx.sub("alpha"), &["afdesk/1", "afdesk/5"]);
    write_flow(&fx.sub("alpha"), "ad-copy", "id: ad-copy\n");
    fs::remove_file(fx.sub("alpha").join(".agent-flow/team.yaml")).expect("no default workflow");
    commit_flows(&fx.sub("alpha"));
    (fx, seeded)
}

fn start_args(request_id: &str, workflow: Option<&str>) -> Value {
    let mut args = json!({
        "requestId": request_id,
        "provider": "claude",
        "model": "claude-sonnet-4-5",
        "ownedPaths": ["src/a.rs"],
        "prompt": "implement the change",
    });
    if let Some(workflow) = workflow {
        args["composition"] = json!(workflow);
    }
    args
}

pub(super) async fn pm_calls(fx: &Fx, seeded: &Seeded, text: &str, calls: Value) -> Value {
    fs::write(fx.sub("logs").join("calls.json"), calls.to_string()).expect("calls");
    fx.pm_turn(seeded, "calls", text).await
}

fn task_spec_path(fx: &Fx, request_id: &str) -> PathBuf {
    fx.sub("data/pm-specs").join(format!("{request_id}.md"))
}

pub(super) fn expected_start(fx: &Fx, slice_id: &str, workflow: Option<&str>) -> String {
    let head = format!(
        "start --request-id {FIXED_REQUEST} --origin card:{slice_id} --host 0190a1b2-c3d4-7e5f-8a9b-00000000f00d"
    );
    let chosen = workflow.map_or(String::new(), |name| format!(" --composition {name}"));
    let spec = task_spec_path(fx, FIXED_REQUEST);
    let spec = spec.display();
    if cfg!(target_os = "macos") {
        format!(
            "{head} --exec-arg --model --exec-arg claude-sonnet-4-5 --provider claude{chosen} --spec {spec} implement the change"
        )
    } else {
        format!(
            "{head} --provider claude{chosen} --spec {spec} --model worker=claude-sonnet-4-5 implement the change"
        )
    }
}

fn workflow_row<'a>(rows: &'a [Value], selector: &str) -> &'a Value {
    rows.iter()
        .find(|row| row["id"] == selector)
        .unwrap_or_else(|| panic!("missing workflow {selector}: {rows:?}"))
}

pub(super) fn stored_slices(fx: &Fx, seeded: &Seeded) -> usize {
    fx.db()
        .list_pm_swarm_slices(&seeded.project_id)
        .expect("slices")
        .len()
}

async fn check_provider_picks_a_user_made_workflow(provider: &str) {
    let (fx, seeded) = workflow_fixture("wf-pick", provider).await;
    let record = pm_calls(
        &fx,
        &seeded,
        "choose our own workflow",
        json!([
            ["list", "get_project_status", {"filter": "workflow"}],
            ["start", "start_session", start_args(FIXED_REQUEST, Some(AD_FLOW))],
        ]),
    )
    .await;

    let start = assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some(AD_FLOW))]
    );
    assert_eq!(fx.af_start_env_lines(), vec!["unset".to_string()]);

    let list = assert_ok_envelope(pm_entry(&record, "list"), "afdesk.pm-status/1");
    let rows = list["rows"].as_array().expect("rows");
    assert!(rows.iter().all(|row| row["kind"] == "workflow"), "{list}");
    assert_eq!(workflow_row(rows, "bugfix")["state"], "ready");
    assert_eq!(workflow_row(rows, AD_FLOW)["state"], "ready");
    assert_eq!(workflow_row(rows, "parallel")["state"], "needs_managed");
}

#[tokio::test]
async fn claude_pm_starts_a_user_made_workflow() {
    check_provider_picks_a_user_made_workflow("claude").await;
}

#[tokio::test]
async fn codex_pm_starts_a_user_made_workflow() {
    check_provider_picks_a_user_made_workflow("codex").await;
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn agy_pm_starts_a_user_made_workflow() {
    check_provider_picks_a_user_made_workflow("agy").await;
}

#[tokio::test]
async fn start_without_a_workflow_hands_over_the_requirements_of_the_task() {
    let (fx, seeded) = workflow_fixture("wf-none", "claude").await;
    write_team_yaml(
        &fx.sub("alpha"),
        "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
    );
    let record = pm_calls(
        &fx,
        &seeded,
        "start without a workflow",
        json!([["start", "start_session", start_args(FIXED_REQUEST, None)]]),
    )
    .await;
    let start = assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, None)]
    );
    let spec = fs::read_to_string(task_spec_path(&fx, FIXED_REQUEST)).expect("task spec");
    assert_eq!(
        spec,
        "# implement the change\n\n- task: implement the change (verify: manual)\n"
    );
    assert_eq!(git(&fx.sub("alpha"), &["status", "--porcelain", "src"]), "");

    let listed_request = "0190a1b2-c3d4-7e5f-8a9b-000000001235";
    let mut listed = start_args(listed_request, None);
    listed["ownedPaths"] = json!(["src/b.rs"]);
    listed["prompt"] = json!(
        "Add login.\n- S1: wrong passwords fail (verify: test login_fails)\n- keep it small\n  - S2: wording is clear (verify: manual)"
    );
    let own_request = "0190a1b2-c3d4-7e5f-8a9b-000000001236";
    let mut own = start_args(own_request, None);
    own["ownedPaths"] = json!(["src/c.rs"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "start with listed requirements",
        json!([["listed", "start_session", listed]]),
    )
    .await;
    assert_ok_envelope(pm_entry(&record, "listed"), "afdesk.pm-start-session/1");
    let spec = fs::read_to_string(task_spec_path(&fx, listed_request)).expect("listed spec");
    assert!(
        spec.ends_with(
            "\n\n- S1: wrong passwords fail (verify: test login_fails)\n- S2: wording is clear (verify: manual)\n"
        ),
        "{spec}"
    );

    let project_spec = fx.sub("alpha").join(".agent-flow/spec.md");
    fs::write(&project_spec, "- P1: project rule (verify: manual)\n").expect("project spec");
    commit_flows(&fx.sub("alpha"));
    let record = pm_calls(
        &fx,
        &seeded,
        "start beside the project requirements",
        json!([["own", "start_session", own]]),
    )
    .await;
    assert_ok_envelope(pm_entry(&record, "own"), "afdesk.pm-start-session/1");
    let own_spec = task_spec_path(&fx, own_request);
    let starts = fx.af_start_lines();
    assert!(
        starts
            .last()
            .is_some_and(|start| start.contains(&format!(" --spec {} ", own_spec.display()))),
        "{starts:?}"
    );
    assert_eq!(
        fs::read_to_string(own_spec).expect("own spec"),
        "# implement the change\n\n- task: implement the change (verify: manual)\n"
    );
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn worker_and_effort_choices_without_a_workflow_keep_the_measured_arguments() {
    let (fx, seeded) = workflow_fixture("wf-same", "claude").await;
    write_team_yaml(
        &fx.sub("alpha"),
        "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
    );
    let workers = [
        (
            "claude",
            "claude-sonnet-4-5",
            "src/b.rs",
            "--exec-arg --model --exec-arg claude-sonnet-4-5 --exec-arg --effort --exec-arg high",
        ),
        (
            "codex",
            "gpt-5.2-codex",
            "src/c.rs",
            "--exec-arg -m --exec-arg gpt-5.2-codex --exec-arg -c --exec-arg model_reasoning_effort=\"high\"",
        ),
    ];
    let mut expected = Vec::new();
    for (i, (provider, model, path, exec_args)) in workers.into_iter().enumerate() {
        let request_id = format!("0190a1b2-c3d4-7e5f-8a9b-00000000123{i}");
        let args = json!({
            "requestId": request_id,
            "provider": provider,
            "model": model,
            "effort": "high",
            "ownedPaths": [path],
            "prompt": "implement the change",
        });
        let record = pm_calls(
            &fx,
            &seeded,
            &format!("start a {provider} worker"),
            json!([["start", "start_session", args]]),
        )
        .await;
        let start = assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
        let slice_id = start["slice_id"].as_str().expect("slice id");
        let spec = task_spec_path(&fx, &request_id);
        let spec = spec.display();
        expected.push(format!(
            "start --request-id {request_id} --origin card:{slice_id} --host 0190a1b2-c3d4-7e5f-8a9b-00000000f00d {exec_args} --provider {provider} --spec {spec} implement the change"
        ));
    }
    assert_eq!(fx.af_start_lines(), expected);
}

#[tokio::test]
async fn unusable_workflows_start_nothing_and_leave_the_next_start_free() {
    let (fx, seeded) = workflow_fixture("wf-refuse", "claude").await;
    let alpha = fx.sub("alpha");
    write_flow(&fx.sub("beta"), "beta-only", "id: beta-only\n");
    write_flow(&alpha, "too-many", "broken: yes\n");
    write_flow(&alpha, "splits", "fans_out: yes\n");
    std::os::unix::fs::symlink(
        fx.sub("beta/.agent-flow/compositions/beta-only.yaml"),
        alpha.join(".agent-flow/compositions/linked.yaml"),
    )
    .expect("symlink");
    commit_flows(&alpha);
    let refused = [
        ("nope", "composition_not_found"),
        ("ad-copy", "composition_not_found"),
        ("--help", "composition_not_found"),
        (
            ".agent-flow/compositions/beta-only.yaml",
            "composition_not_found",
        ),
        (
            ".agent-flow/compositions/../../../beta/.agent-flow/compositions/beta-only.yaml",
            "composition_not_found",
        ),
        (
            ".agent-flow/compositions/too-many.yaml",
            "composition_invalid",
        ),
        (
            ".agent-flow/compositions/linked.yaml",
            "composition_invalid",
        ),
        ("orchestrate", "composition_needs_managed"),
        ("parallel", "composition_needs_managed"),
        (
            ".agent-flow/compositions/splits.yaml",
            "composition_needs_managed",
        ),
    ];
    let head = git(&alpha, &["rev-parse", "HEAD"]);
    let mut calls: Vec<Value> = refused
        .iter()
        .enumerate()
        .map(|(i, (selector, _))| {
            let args = start_args(&format!("req-refused-{i}"), Some(selector));
            json!([selector, "start_session", args])
        })
        .collect();
    calls.extend(refused.iter().map(|(selector, _)| {
        let slice = |name: &str, workflow: &str| {
            json!({
                "ref": name,
                "task": "Update the module",
                "ownedPaths": [format!("src/{name}.rs")],
                "acceptanceCommand": "cargo test",
                "provider": "claude",
                "model": "claude-sonnet-4-5",
                "composition": workflow,
            })
        };
        json!([
            format!("plan {selector}"),
            "plan_slices",
            {"baseOid": head, "slices": [slice("a", "bugfix"), slice("b", selector)]}
        ])
    }));
    let record = pm_calls(&fx, &seeded, "try unusable workflows", Value::Array(calls)).await;
    for (selector, code) in refused {
        assert_eq!(
            error_code(pm_entry(&record, selector)).as_deref(),
            Some(code),
            "{selector}: {record}"
        );
        assert_eq!(
            error_code(pm_entry(&record, &format!("plan {selector}"))).as_deref(),
            Some(code),
            "{selector} in a plan: {record}"
        );
    }
    let reason = |label: &str| {
        envelope(pm_entry(&record, label))["error"]["message"]
            .as_str()
            .expect("message")
            .to_string()
    };
    assert!(reason(".agent-flow/compositions/too-many.yaml").contains("rounds_max 11"));
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    let record = pm_calls(
        &fx,
        &seeded,
        "fix the workflow name and start",
        json!([
            [
                "refused",
                "start_session",
                start_args("req-refused-last", Some("nope"))
            ],
            [
                "start",
                "start_session",
                start_args(FIXED_REQUEST, Some("bugfix"))
            ],
        ]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "refused")).as_deref(),
        Some("composition_not_found")
    );
    let start = assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some("bugfix"))]
    );
}

#[tokio::test]
async fn old_project_engine_refuses_user_made_workflows_before_anything_is_saved() {
    let (fx, seeded) = workflow_fixture("wf-old-kit", "claude").await;
    write_kit(&fx.sub("alpha"), &["afdesk/1", "afdesk/4"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "choose a workflow on an old engine",
        json!([
            ["list", "get_project_status", {"filter": "workflow"}],
            ["user_made", "start_session", start_args("req-old-kit", Some(AD_FLOW))],
        ]),
    )
    .await;
    let list = assert_ok_envelope(pm_entry(&record, "list"), "afdesk.pm-status/1");
    let rows = list["rows"].as_array().expect("rows");
    let user_made = workflow_row(rows, AD_FLOW);
    assert_eq!(user_made["state"], "invalid");
    assert!(
        user_made["summary"].as_str().unwrap().contains("afdesk/5"),
        "{user_made}"
    );
    assert_eq!(workflow_row(rows, "bugfix")["state"], "ready");
    assert_eq!(
        error_code(pm_entry(&record, "user_made")).as_deref(),
        Some("composition_invalid"),
        "{record}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    let record = pm_calls(
        &fx,
        &seeded,
        "use a built-in workflow instead",
        json!([
            [
                "again",
                "start_session",
                start_args("req-old-kit-2", Some(AD_FLOW))
            ],
            [
                "built_in",
                "start_session",
                start_args(FIXED_REQUEST, Some("bugfix"))
            ],
        ]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "again")).as_deref(),
        Some("composition_invalid")
    );
    let start = assert_ok_envelope(pm_entry(&record, "built_in"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some("bugfix"))]
    );
}

const ACP_BRANCH: &str = "if \"acp\" in argv:\n";
const CLAUDE_MODEL_LIST: &str = r#"if "--print" in argv and "--input-format" in argv:
    sys.stdin.readline()
    models = [{"value": "claude-sonnet-4-5"}, {"value": "claude-haiku-4-5"}]
    models.append({"value": "claude-opus-5-5", "supportedEffortLevels": ["high"]})
    reply = {"subtype": "success", "request_id": "req_1", "response": {"models": models}}
    emit({"type": "control_response", "response": reply})
    sys.exit(0)

"#;

#[tokio::test]
async fn policy_checks_the_worker_model_when_step_models_use_the_same_flag() {
    let (fx, seeded) = workflow_fixture("wf-policy", "claude").await;
    fs::write(fx.sub("stage-models"), "model_role_prefix").expect("stage models");
    let allowed = ["default", "claude-sonnet-4-5", "claude-opus-5-5"]
        .map(|model| json!({"provider": "claude", "model": model, "account": "default"}));
    let (status, body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {"allowlist": allowed},
                "af": {"workflowDefaults": {"bugfix": {
                    "provider": "claude",
                    "model": "claude-sonnet-4-5",
                    "steps": {
                        "plan": {"provider": "claude", "model": "claude-opus-5-5", "effort": "high"}
                    },
                }}},
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&body));

    let record = pm_calls(
        &fx,
        &seeded,
        "start with an allowed worker model",
        json!([[
            "allowed",
            "start_session",
            start_args(FIXED_REQUEST, Some("bugfix"))
        ]]),
    )
    .await;
    assert_ok_envelope(pm_entry(&record, "allowed"), "afdesk.pm-start-session/1");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0].contains("--model plan=claude:claude-opus-5-5 --effort plan=high"),
        "{}",
        starts[0]
    );

    let mut default_model = start_args("0190a1b2-c3d4-7e5f-8a9b-000000001236", Some("bugfix"));
    default_model["model"] = json!("default");
    default_model["ownedPaths"] = json!(["src/c.rs"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "start with the default worker model",
        json!([["default", "start_session", default_model]]),
    )
    .await;
    assert_ok_envelope(pm_entry(&record, "default"), "afdesk.pm-start-session/1");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    assert!(
        starts[1].contains("--model plan=claude:claude-opus-5-5 --effort plan=high")
            && !starts[1].contains("worker="),
        "{}",
        starts[1]
    );

    let claude = fx.sub("bin").join("claude");
    let script = fs::read_to_string(&claude).expect("fake claude");
    let listing = script.replacen(ACP_BRANCH, &format!("{CLAUDE_MODEL_LIST}{ACP_BRANCH}"), 1);
    assert_ne!(listing, script);
    write_exec(&claude, &listing);
    let (status, body) = fx
        .api(Method::POST, "/api/providers/claude/refresh-models", None)
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&body));
    assert_eq!(body["status"], "live", "{}", body["error"]);

    let af_script = fs::read_to_string(fx.sub("fake-af.sh")).expect("fake af");
    write_exec(&fx.sub("fake-af.sh"), &format!("{af_script}\n"));
    let screen_start = |model: &str| {
        json!({
            "project": seeded.project_id,
            "title": "Start from the screen",
            "task": "implement the change",
            "provider": "claude",
            "model": model,
            "composition": "bugfix",
        })
    };
    let (status, body) = fx
        .api(Method::POST, "/api/af/start", Some(screen_start("default")))
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&body));
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 3, "{starts:?}");
    assert!(
        starts[2].contains("--model plan=claude:claude-opus-5-5 --effort plan=high")
            && !starts[2].contains("worker="),
        "{}",
        starts[2]
    );
    let (status, body) = fx
        .api(
            Method::POST,
            "/api/af/start",
            Some(screen_start("claude-haiku-4-5")),
        )
        .await;
    assert_eq!(
        status,
        StatusCode::CONFLICT,
        "{}",
        redact_api_payload(&body)
    );
    assert_eq!(body["error"]["code"], "model_not_allowed", "{body}");

    let mut other_model = start_args("0190a1b2-c3d4-7e5f-8a9b-000000001235", Some("bugfix"));
    other_model["model"] = json!("claude-haiku-4-5");
    other_model["ownedPaths"] = json!(["src/b.rs"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "start with a worker model that is not allowed",
        json!([["denied", "start_session", other_model]]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "denied")).as_deref(),
        Some("model_not_allowed"),
        "{record}"
    );
    assert_eq!(fx.af_start_lines().len(), 3, "{:?}", fx.af_start_lines());
}

#[tokio::test]
async fn workflow_step_models_follow_the_settings_or_refuse_to_start() {
    let (fx, seeded) = workflow_fixture("wf-steps", "claude").await;
    let (status, body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({"af": {"workflowDefaults": {"bugfix": {
                "provider": "claude",
                "model": "claude-sonnet-4-5",
                "steps": {
                    "plan": {"provider": "claude", "model": "claude-opus-5-5", "effort": "high"}
                },
            }}}})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&body));

    let record = pm_calls(
        &fx,
        &seeded,
        "start before af can set step models",
        json!([[
            "start",
            "start_session",
            start_args("req-steps-1", Some("bugfix"))
        ]]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "start")).as_deref(),
        Some("capability_unavailable"),
        "{record}"
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    fs::write(fx.sub("stage-models"), "stage_model_flag").expect("stage models");
    let record = pm_calls(
        &fx,
        &seeded,
        "start after af can set step models",
        json!([[
            "start",
            "start_session",
            start_args(FIXED_REQUEST, Some("bugfix"))
        ]]),
    )
    .await;
    assert_ok_envelope(pm_entry(&record, "start"), "afdesk.pm-start-session/1");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 1, "{starts:?}");
    assert!(
        starts[0].contains("--stage-model plan=claude:claude-opus-5-5 --stage-effort plan=high"),
        "{}",
        starts[0]
    );
    assert!(starts[0].contains("--composition bugfix"), "{}", starts[0]);
}

#[tokio::test]
async fn read_only_phone_cannot_make_the_pm_start_a_workflow() {
    let (fx, seeded) = workflow_fixture("wf-phone", "claude").await;
    let (status, pair) = fx
        .api(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({"scope": "mobile:readonly", "allowLoopback": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "pairing code");
    let (status, exchanged) = fx
        .api(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({"code": pair["code"], "deviceName": "Read-only phone"})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "pairing exchange");
    let phone = exchanged["sessionToken"].as_str().expect("phone token");
    fs::write(
        fx.sub("logs").join("calls.json"),
        json!([[
            "start",
            "start_session",
            start_args(FIXED_REQUEST, Some("bugfix"))
        ]])
        .to_string(),
    )
    .expect("calls");
    fx.set_scenario("calls");
    let turns = fx.session_turn_count(&seeded.pm_session).await;
    let path = format!("/api/sessions/{}/messages", seeded.pm_session);
    let message = json!({"text": "start from the phone"});
    let (status, _) = fx
        .api_with_token(Method::POST, &path, Some(message.clone()), phone)
        .await
        .expect("http");
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(fx.session_turn_count(&seeded.pm_session).await, turns);
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());

    let (status, _) = fx.api(Method::POST, &path, Some(message)).await;
    assert_eq!(status, StatusCode::OK);
    fx.wait_idle(&seeded.pm_session, turns + 1).await;
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
}

struct UnknownClient {
    port: u16,
    headers: Vec<(String, String)>,
}

impl UnknownClient {
    async fn rpc(&self, method: &str, params: Value) -> Value {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut request = Request::builder()
            .method(Method::POST)
            .uri("/mcp")
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("content-type", "application/json");
        for (name, value) in &self.headers {
            request = request.header(name, value);
        }
        let body = json!({"jsonrpc": "2.0", "id": 1, "method": method, "params": params});
        let response = tx
            .send_request(
                request
                    .body(Full::new(Bytes::from(body.to_string())))
                    .unwrap(),
            )
            .await
            .expect("send");
        let raw = response
            .into_body()
            .collect()
            .await
            .expect("body")
            .to_bytes();
        serde_json::from_slice(&raw).expect("rpc json")
    }

    async fn tool(&self, name: &str, arguments: Value) -> Value {
        self.rpc("tools/call", json!({"name": name, "arguments": arguments}))
            .await
    }
}

#[tokio::test]
async fn never_seen_client_reads_every_page_and_starts_a_user_made_workflow() {
    let (fx, seeded) = workflow_fixture("wf-unseen", "claude").await;
    for i in 0..24 {
        write_flow(
            &fx.sub("alpha"),
            &format!("team-flow-{i:02}"),
            &format!("id: team-flow-{i:02}\n"),
        );
    }
    commit_flows(&fx.sub("alpha"));
    fx.set_scenario("handoff");
    fx.clear_records();
    let text = "hand the tools over";
    let (status, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{}/messages", seeded.pm_session),
            Some(json!({"text": text})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{}", redact_api_payload(&out));
    let handoff = fx.sub("logs").join("handoff.json");
    fx.wait_signal_file(
        TurnTarget::turn_id(
            &seeded.pm_session,
            out["turnId"].as_str().expect("turn"),
            text,
        ),
        "handoff",
        "tool server address",
        &handoff,
    )
    .await;
    let server: Value =
        serde_json::from_str(&fs::read_to_string(&handoff).expect("handoff")).expect("json");
    let url = server["url"].as_str().expect("url");
    let port = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|rest| rest.strip_suffix("/mcp"))
        .and_then(|port| port.parse().ok())
        .unwrap_or_else(|| panic!("unexpected tool server address: {url}"));
    let client = UnknownClient {
        port,
        headers: server["headers"]
            .as_object()
            .expect("headers")
            .iter()
            .map(|(name, value)| (name.clone(), value.as_str().unwrap().to_string()))
            .collect(),
    };
    let hello = client
        .rpc(
            "initialize",
            json!({
                "protocolVersion": "2025-06-18",
                "capabilities": {},
                "clientInfo": {"name": "brand-new-agent", "version": "0"},
            }),
        )
        .await;
    assert!(hello["result"]["serverInfo"].is_object(), "{hello}");

    let mut seen = BTreeSet::new();
    let mut cursor = Value::Null;
    let mut pages = 0;
    loop {
        let mut args = json!({"filter": "workflow"});
        if let Some(next) = cursor.as_str() {
            args["cursor"] = json!(next);
        }
        let reply = client.tool("get_project_status", args).await;
        let page = assert_ok_envelope(&reply, "afdesk.pm-status/1");
        pages += 1;
        assert!(page.to_string().len() <= 4096, "{}", page.to_string().len());
        assert_eq!(page["total_rows"], 32, "{page}");
        for row in page["rows"].as_array().expect("rows") {
            assert!(seen.insert(row["id"].as_str().unwrap().to_string()));
        }
        cursor = page["next_cursor"].clone();
        if cursor.is_null() {
            break;
        }
        assert_eq!(page["truncated"], true, "{page}");
    }
    assert!(pages > 1, "the list must not fit one page");
    assert_eq!(seen.len(), 32, "{seen:?}");
    assert!(
        seen.contains(AD_FLOW) && seen.contains("bugfix"),
        "{seen:?}"
    );

    let mut unknown_worker = start_args("req-unseen-worker", Some(AD_FLOW));
    unknown_worker["provider"] = json!("brand-new-agent");
    let refused = client.tool("start_session", unknown_worker).await;
    assert_eq!(error_code(&refused).as_deref(), Some("unknown_provider"));
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());

    let started = client
        .tool("start_session", start_args(FIXED_REQUEST, Some(AD_FLOW)))
        .await;
    let started = assert_ok_envelope(&started, "afdesk.pm-start-session/1");
    let slice_id = started["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some(AD_FLOW))]
    );

    let planned = |name: &str, workflow: Value| {
        json!({
            "ref": name,
            "task": "Update the module",
            "ownedPaths": [format!("src/{name}.rs")],
            "acceptanceCommand": "cargo test",
            "provider": "claude",
            "model": "claude-sonnet-4-5",
            "composition": workflow,
        })
    };
    let head = git(&fx.sub("alpha"), &["rev-parse", "HEAD"]);
    let plan = client
        .tool(
            "plan_slices",
            json!({
                "baseOid": head,
                "slices": [planned("b", json!(AD_FLOW)), planned("c", json!("bugfix"))],
            }),
        )
        .await;
    let plan = assert_ok_envelope(&plan, "afdesk.pm-plan-slices/1");
    let stored = fx
        .db()
        .get_pm_plan(plan["plan_id"].as_str().expect("plan id"))
        .expect("plan")
        .expect("stored plan");
    let stored: Value = serde_json::from_str(&stored.body_json).expect("plan body");
    assert_eq!(stored["slices"][0]["composition"]["selector"], AD_FLOW);
    assert_eq!(stored["slices"][1]["composition"]["selector"], "bugfix");
    assert_eq!(fx.af_start_lines().len(), 1, "{:?}", fx.af_start_lines());
    fs::write(fx.sub("logs").join("go"), "1").expect("go");
    fx.wait_idle(&seeded.pm_session, 2).await;
}

pub(super) fn write_team_yaml(project: &Path, yaml: &str) {
    let dir = project.join(".agent-flow");
    fs::create_dir_all(&dir).expect("af dir");
    fs::write(dir.join("team.yaml"), yaml).expect("team.yaml");
}

fn find_item<'a>(items: &'a [Value], id: &str) -> &'a Value {
    items
        .iter()
        .find(|item| item["id"] == id)
        .unwrap_or_else(|| panic!("missing item {id}: {items:?}"))
}

async fn check_team_yaml_id_pin(provider: &str) {
    let (fx, seeded) = workflow_fixture("wf-team-pin-id", provider).await;
    let alpha = fx.sub("alpha");
    write_team_yaml(
        &alpha,
        "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
    );
    commit_flows(&alpha);

    let (status, list_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list_resp}");
    assert_eq!(list_resp["pinnedComposition"]["kind"], "id");
    assert_eq!(list_resp["pinnedComposition"]["label"], "core-stage1@1");
    assert_eq!(list_resp["pinnedComposition"]["selector"], "core-stage1");
    assert_eq!(list_resp["pinnedComposition"]["routable"], true);
    let builtins = list_resp["builtins"].as_array().expect("builtins");
    let customs = list_resp["customs"].as_array().expect("customs");
    let core_item = find_item(builtins, "core-stage1");
    assert_eq!(core_item["pinned"], true);
    assert_eq!(core_item["selectable"], true);
    assert!(core_item.get("teamPinConflict").is_none());
    let bugfix_item = find_item(builtins, "bugfix");
    assert_eq!(bugfix_item["pinned"], false);
    assert_eq!(bugfix_item["selectable"], false);
    assert_eq!(
        bugfix_item["teamPinConflict"]["code"],
        "composition_conflicts_team_pin"
    );
    assert!(
        bugfix_item["blockedReason"]
            .as_str()
            .unwrap()
            .contains("core-stage1@1")
    );
    let custom_item = find_item(customs, "ad-copy");
    assert_eq!(custom_item["pinned"], false);
    assert_eq!(custom_item["selectable"], false);
    assert_eq!(
        custom_item["teamPinConflict"]["code"],
        "composition_conflicts_team_pin"
    );

    let (detail_status, detail_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions/bugfix?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(detail_status, StatusCode::OK, "{detail_resp}");
    assert_eq!(detail_resp["pinnedComposition"]["label"], "core-stage1@1");
    assert_eq!(detail_resp["item"]["selectable"], false);

    let head = git(&alpha, &["rev-parse", "HEAD"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "team pinned workflow checks",
        json!([
            ["list", "get_project_status", {"filter": "workflow"}],
            ["bugfix", "start_session", start_args("req-pin-bugfix", Some("bugfix"))],
            ["custom", "start_session", start_args("req-pin-custom", Some(AD_FLOW))],
            [
                "plan",
                "plan_slices",
                {
                    "baseOid": head,
                    "slices": [
                        {
                            "ref": "a",
                            "task": "Update a",
                            "ownedPaths": ["src/a.rs"],
                            "acceptanceCommand": "cargo test",
                            "provider": "claude",
                            "model": "claude-sonnet-4-5",
                            "composition": "core-stage1"
                        },
                        {
                            "ref": "b",
                            "task": "Update b",
                            "ownedPaths": ["src/b.rs"],
                            "acceptanceCommand": "cargo test",
                            "provider": "claude",
                            "model": "claude-sonnet-4-5",
                            "composition": "bugfix"
                        }
                    ]
                }
            ],
        ]),
    )
    .await;

    let list = assert_ok_envelope(pm_entry(&record, "list"), "afdesk.pm-status/1");
    let rows = list["rows"].as_array().expect("rows");
    let core_row = workflow_row(rows, "core-stage1");
    assert_eq!(core_row["state"], "ready");
    assert!(core_row["summary"].as_str().unwrap().contains("(pinned)"));
    let bugfix_row = workflow_row(rows, "bugfix");
    assert_eq!(bugfix_row["state"], "blocked_by_team_pin");
    assert!(
        bugfix_row["summary"]
            .as_str()
            .unwrap()
            .contains("core-stage1@1")
    );
    assert_eq!(workflow_row(rows, AD_FLOW)["state"], "blocked_by_team_pin");
    assert_eq!(
        error_code(pm_entry(&record, "bugfix")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(
        error_code(pm_entry(&record, "custom")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(
        error_code(pm_entry(&record, "plan")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    let record = pm_calls(
        &fx,
        &seeded,
        "retry with pinned workflow in same conversation",
        json!([[
            "pinned",
            "start_session",
            start_args(FIXED_REQUEST, Some("core-stage1"))
        ],]),
    )
    .await;
    let start = assert_ok_envelope(pm_entry(&record, "pinned"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some("core-stage1"))]
    );
}

#[tokio::test]
async fn claude_team_yaml_id_pin_blocks_conflicting_flows_before_slice_creation() {
    check_team_yaml_id_pin("claude").await;
}

#[tokio::test]
async fn codex_team_yaml_id_pin_blocks_conflicting_flows_before_slice_creation() {
    check_team_yaml_id_pin("codex").await;
}

#[tokio::test]
async fn team_yaml_path_pin_and_invalid_pin_block_all_starts_before_slice_creation() {
    let (fx, seeded) = workflow_fixture("wf-team-pin-path", "claude").await;
    let alpha = fx.sub("alpha");
    let digest = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    write_team_yaml(
        &alpha,
        &format!(
            "schema: 1\ncomposition:\n  path: .agent-flow/compositions/team.yaml\n  blob_digest: {digest}\n"
        ),
    );
    commit_flows(&alpha);

    let (status, list_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list_resp}");
    assert_eq!(list_resp["pinnedComposition"]["kind"], "path");
    assert_eq!(list_resp["pinnedComposition"]["routable"], false);
    assert!(
        list_resp["pinnedComposition"]["reason"]
            .as_str()
            .unwrap()
            .contains("does not run a path-pinned")
    );
    for item in list_resp["builtins"]
        .as_array()
        .expect("builtins")
        .iter()
        .chain(list_resp["customs"].as_array().expect("customs"))
    {
        assert_eq!(item["selectable"], false, "{item}");
        assert_eq!(item["pinned"], false, "{item}");
        assert_eq!(
            item["teamPinConflict"]["code"], "composition_conflicts_team_pin",
            "{item}"
        );
    }

    let head = git(&alpha, &["rev-parse", "HEAD"]);
    let record = pm_calls(
        &fx,
        &seeded,
        "path pin blocks every start",
        json!([
            ["list", "get_project_status", {"filter": "workflow"}],
            ["explicit", "start_session", start_args("req-path-exp", Some("core-stage1"))],
            ["default", "start_session", start_args("req-path-def", None)],
            [
                "plan_default",
                "plan_slices",
                {
                    "baseOid": head,
                    "slices": [
                        {
                            "ref": "a",
                            "task": "Update a",
                            "ownedPaths": ["src/a.rs"],
                            "acceptanceCommand": "cargo test",
                            "provider": "claude",
                            "model": "claude-sonnet-4-5"
                        },
                        {
                            "ref": "b",
                            "task": "Update b",
                            "ownedPaths": ["src/b.rs"],
                            "acceptanceCommand": "cargo test",
                            "provider": "claude",
                            "model": "claude-sonnet-4-5"
                        }
                    ]
                }
            ],
        ]),
    )
    .await;
    let list = assert_ok_envelope(pm_entry(&record, "list"), "afdesk.pm-status/1");
    let rows = list["rows"].as_array().expect("rows");
    assert!(!rows.is_empty());
    for row in rows {
        assert_eq!(row["state"], "blocked_by_team_pin", "{row}");
        assert!(
            row["summary"]
                .as_str()
                .unwrap()
                .contains("does not run a path-pinned"),
            "{row}"
        );
    }
    for label in ["explicit", "default", "plan_default"] {
        assert_eq!(
            error_code(pm_entry(&record, label)).as_deref(),
            Some("composition_conflicts_team_pin"),
            "{label}: {record}"
        );
    }
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    write_team_yaml(&alpha, "schema: 1\ncomposition: core-stage1\n");
    let (status, invalid_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{invalid_resp}");
    assert_eq!(invalid_resp["pinnedComposition"]["kind"], "invalid");
    let record = pm_calls(
        &fx,
        &seeded,
        "invalid pin fails closed",
        json!([
            ["default", "start_session", start_args("req-inv-def", None)],
            [
                "explicit",
                "start_session",
                start_args("req-inv-exp", Some("core-stage1"))
            ],
        ]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "default")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(
        error_code(pm_entry(&record, "explicit")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(stored_slices(&fx, &seeded), 0);

    let team_path = alpha.join(".agent-flow").join("team.yaml");
    fs::remove_file(&team_path).expect("rm team.yaml");
    let outside = fx.root.join("outside-team.yaml");
    fs::write(
        &outside,
        "schema: 1\ncomposition: { id: bugfix, version: 1 }\n",
    )
    .expect("outside");
    std::os::unix::fs::symlink(&outside, &team_path).expect("symlink team.yaml");
    let (status, sym_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{sym_resp}");
    assert_eq!(sym_resp["pinnedComposition"]["kind"], "invalid");
    let record = pm_calls(
        &fx,
        &seeded,
        "symlink pin fails closed",
        json!([["default", "start_session", start_args("req-sym-def", None)],]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "default")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(stored_slices(&fx, &seeded), 0);
}

#[tokio::test]
async fn team_yaml_opt_in_pin_blocks_default_start_and_allows_explicit_doc_stage1() {
    let (fx, seeded) = workflow_fixture("wf-team-pin-optin", "claude").await;
    let alpha = fx.sub("alpha");
    write_team_yaml(
        &alpha,
        "schema: 1\ncomposition:\n  id: doc-stage1\n  version: 1\n",
    );
    commit_flows(&alpha);

    let (status, list_resp) = fx
        .api(
            Method::GET,
            &format!("/api/af/compositions?project={}", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{list_resp}");
    assert_eq!(list_resp["pinnedComposition"]["kind"], "id");
    assert_eq!(list_resp["pinnedComposition"]["label"], "doc-stage1@1");
    assert_eq!(list_resp["pinnedComposition"]["selector"], "doc-stage1");
    assert_eq!(list_resp["pinnedComposition"]["routable"], false);
    assert!(
        list_resp["pinnedComposition"]["reason"]
            .as_str()
            .unwrap()
            .contains("opt-in")
    );
    let builtins = list_resp["builtins"].as_array().expect("builtins");
    let doc_item = find_item(builtins, "doc-stage1");
    assert_eq!(doc_item["pinned"], true);
    assert_eq!(doc_item["selectable"], true);
    let bugfix_item = find_item(builtins, "bugfix");
    assert_eq!(bugfix_item["pinned"], false);
    assert_eq!(bugfix_item["selectable"], false);
    assert_eq!(bugfix_item["teamPinConflict"]["routable"], false);

    let record = pm_calls(
        &fx,
        &seeded,
        "opt-in pin blocks default start",
        json!([
            [
                "default",
                "start_session",
                start_args("req-optin-def", None)
            ],
            [
                "bugfix",
                "start_session",
                start_args("req-optin-bugfix", Some("bugfix"))
            ],
        ]),
    )
    .await;
    assert_eq!(
        error_code(pm_entry(&record, "default")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert_eq!(
        error_code(pm_entry(&record, "bugfix")).as_deref(),
        Some("composition_conflicts_team_pin")
    );
    assert!(fx.af_start_lines().is_empty(), "{:?}", fx.af_start_lines());
    assert_eq!(stored_slices(&fx, &seeded), 0);

    let record = pm_calls(
        &fx,
        &seeded,
        "explicit doc-stage1 succeeds",
        json!([[
            "explicit",
            "start_session",
            start_args(FIXED_REQUEST, Some("doc-stage1"))
        ]]),
    )
    .await;
    let start = assert_ok_envelope(pm_entry(&record, "explicit"), "afdesk.pm-start-session/1");
    let slice_id = start["slice_id"].as_str().expect("slice id");
    assert_eq!(
        fx.af_start_lines(),
        vec![expected_start(&fx, slice_id, Some("doc-stage1"))]
    );
}
