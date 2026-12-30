#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, CapabilityUnavailableReason,
    CreateBotRequest, CreateBotWorkflowRequest, DeskClient, DeskConfig, WorkflowStepKind,
    WorkflowTriggerSpec, is_capability_available, resolve_capability_state,
};

struct TempServer {
    child: Option<Child>,
    root: PathBuf,
    url: String,
    token: String,
}

impl Drop for TempServer {
    fn drop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn spawn_real_server(label: &str) -> TempServer {
    let bin = test_server_bin::af_desk_server_bin();
    let migrations_dir = test_server_bin::migrations_dir();
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = std::env::temp_dir()
        .canonicalize()
        .expect("canonical temp dir")
        .join(format!("af-pr10-{label}-{}-{nanos}", std::process::id()));
    std::fs::create_dir(&root).expect("create server root");
    let mut server = TempServer {
        child: None,
        root: root.clone(),
        url: String::new(),
        token: format!("pr10-e2e-token-{nanos}"),
    };
    for dir in ["bin", "data", "home", "lock"] {
        std::fs::create_dir(root.join(dir)).expect("create server directory");
    }
    let home = root.join("home");
    let empty_bin = root.join("bin");

    let mut child = Command::new(&bin)
        .env_clear()
        .current_dir(&home)
        .env("HOME", &home)
        .env("PATH", "/usr/bin:/bin")
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TOKEN", &server.token)
        .env("AFDESK_ISOLATED_BIN_DIR", &empty_bin)
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(&migrations_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take();
    server.child = Some(child);
    let reader = BufReader::new(stdout.expect("server stdout"));

    let (sender, receiver) = mpsc::channel();
    std::thread::spawn(move || {
        for line in reader.lines().map_while(Result::ok) {
            let _ = sender.send(line);
        }
    });
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        let line = receiver
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))
            .expect("af-desk-server did not emit ready JSON");
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(line.trim())
            && val.get("ready").and_then(serde_json::Value::as_bool) == Some(true)
            && let Some(url) = val.get("url").and_then(serde_json::Value::as_str)
        {
            server.url = url.to_string();
            return server;
        }
    }
    panic!("af-desk-server did not emit ready JSON before the deadline");
}

fn current_thread_runtime() -> tokio::runtime::Runtime {
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime")
}

fn desk_client(srv: &TempServer) -> DeskClient {
    let config = DeskConfig::new(srv.url.clone(), srv.token.clone()).expect("desk config");
    DeskClient::new(config).expect("desk client")
}

#[test]
fn real_server_snapshot_reports_adr35_section5_capability_states() {
    let srv = spawn_real_server("capabilities");
    let rt = current_thread_runtime();
    let client = desk_client(&srv);
    let snapshot = rt
        .block_on(client.get_snapshot())
        .expect("GET /api/snapshot from real af-desk-server");

    let caps = snapshot
        .capabilities
        .as_ref()
        .expect("snapshot must carry schema=1 capabilities");
    assert_eq!(caps.schema, CAPABILITIES_SCHEMA);

    let handoff_id = CapabilityId::BotsWorkflowHandoffSteps;
    assert_eq!(
        resolve_capability_state(Some(caps), handoff_id),
        Some(CapabilityState::Available),
        "server default must open {}",
        handoff_id.id()
    );
    assert!(
        is_capability_available(Some(caps), handoff_id),
        "available capability must open {}",
        handoff_id.id()
    );
    assert!(
        !is_capability_available(None, handoff_id),
        "missing capabilities must fail closed for {}",
        handoff_id.id()
    );
    let mut without_handoff = caps.clone();
    assert_eq!(
        without_handoff.items.remove(handoff_id.id()),
        Some(CapabilityState::Available)
    );
    assert!(
        !is_capability_available(Some(&without_handoff), handoff_id),
        "missing item must fail closed for {}",
        handoff_id.id()
    );

    let gpui_hidden_ids = [
        CapabilityId::BotsWorkflowTriggersSkills,
        CapabilityId::AfStageModels,
        CapabilityId::AfParallelReview,
        CapabilityId::AfEffortMax,
        CapabilityId::AfUnverifiedStartModels,
        CapabilityId::SessionsPrFeedback,
        CapabilityId::SettingsUtilityModel,
    ];

    for id in gpui_hidden_ids {
        let state = resolve_capability_state(Some(caps), id);
        let opened = matches!(
            id,
            CapabilityId::BotsWorkflowTriggersSkills
                | CapabilityId::SessionsPrFeedback
                | CapabilityId::SettingsUtilityModel
        );
        match id {
            _ if opened => assert_eq!(
                state,
                Some(CapabilityState::Available),
                "server must open {}",
                id.id()
            ),
            CapabilityId::AfStageModels | CapabilityId::AfEffortMax => assert!(
                matches!(
                    state,
                    Some(CapabilityState::Unavailable {
                        reason: CapabilityUnavailableReason::Disabled
                            | CapabilityUnavailableReason::MissingDependency,
                    })
                ),
                "absent af CLI must close {}: {state:?}",
                id.id()
            ),
            _ => assert_eq!(
                state,
                Some(CapabilityState::Unavailable {
                    reason: CapabilityUnavailableReason::Disabled,
                }),
                "server default must disable {}",
                id.id()
            ),
        }
        assert_eq!(
            is_capability_available(Some(caps), id),
            opened,
            "helper must follow the server state for {}",
            id.id()
        );
        assert!(
            !is_capability_available(None, id),
            "missing capabilities must fail closed for {}",
            id.id()
        );
    }

    let enabled = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: gpui_hidden_ids
            .into_iter()
            .chain([handoff_id])
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect::<BTreeMap<_, _>>(),
        ..Default::default()
    };
    for id in gpui_hidden_ids.into_iter().chain([handoff_id]) {
        assert!(
            is_capability_available(Some(&enabled), id),
            "enabled capability must open {}",
            id.id()
        );
    }
}

#[test]
fn real_server_saves_workflows_and_parks_ai_and_review_handoffs() {
    let srv = spawn_real_server("workflows");
    let rt = current_thread_runtime();
    let client = desk_client(&srv);

    rt.block_on(async {
        let bot = client
            .create_bot(&CreateBotRequest {
                slug: "pr10-workflow-policy".to_string(),
                display_name: "Workflow Policy Bot".to_string(),
                kind: "specialist".to_string(),
                role: "ops".to_string(),
                autonomy_level: 2,
                ..Default::default()
            })
            .await
            .expect("create bot");

        let mut saved = Vec::new();
        for kind in [
            WorkflowStepKind::Ai,
            WorkflowStepKind::Review,
            WorkflowStepKind::DelegateAf,
        ] {
            let name = format!("Policy {}", kind.wire_value());
            let step = kind.default_step_json(0);
            let created = client
                .create_bot_workflow(
                    &bot.bot_id,
                    &CreateBotWorkflowRequest {
                        workflow_id: None,
                        name: name.clone(),
                        description: None,
                        enabled: Some(true),
                        trigger: WorkflowTriggerSpec::Manual,
                        skill_ids: Vec::new(),
                        steps: vec![step.clone()],
                    },
                )
                .await
                .expect("save workflow definition");
            assert_eq!(created.bot_id, bot.bot_id);
            saved.push((kind, created.workflow_id, name, step));
        }

        let mut started_runs = Vec::new();
        let mut run_ids = BTreeSet::new();
        let mut handoff_ids = BTreeSet::new();
        let mut ai_run_handoff = None;
        for (kind, workflow_id, name, step) in saved
            .iter()
            .filter(|(kind, ..)| *kind != WorkflowStepKind::DelegateAf)
        {
            let run = client
                .run_bot_workflow(&bot.bot_id, workflow_id)
                .await
                .unwrap_or_else(|error| panic!("{name}: expected handoff run, got {error}"));
            assert!(!run.workflow_run_id.is_empty(), "{name}: missing run id");
            assert!(
                run_ids.insert(run.workflow_run_id.clone()),
                "{name}: duplicate workflow_run_id {}",
                run.workflow_run_id
            );
            assert_eq!(run.bot_id, bot.bot_id, "{name}");
            assert_eq!(&run.workflow_id, workflow_id, "{name}");
            assert_eq!(run.status, "WAITING_HANDOFF", "{name}: {run:?}");
            assert_eq!(run.step_count, 1, "{name}: {run:?}");
            assert_eq!(run.completed_steps, 0, "{name}: {run:?}");
            assert_eq!(run.current_step_index, 0, "{name}: {run:?}");

            let trace = client
                .get_workflow_run_steps(&run.workflow_run_id)
                .await
                .unwrap_or_else(|error| panic!("{name}: read steps failed: {error}"));
            assert_eq!(
                trace.workflow_run.workflow_run_id, run.workflow_run_id,
                "{name}"
            );
            assert_eq!(&trace.workflow_run.workflow_id, workflow_id, "{name}");
            assert_eq!(trace.workflow_run.bot_id, bot.bot_id, "{name}");
            assert_eq!(trace.workflow_run.step_count, 1, "{name}: {trace:?}");
            assert_eq!(trace.workflow_run.completed_steps, 0, "{name}: {trace:?}");
            assert_eq!(
                trace.workflow_run.current_step_index, 0,
                "{name}: {trace:?}"
            );
            assert_ne!(trace.workflow_run.status, "SUCCEEDED", "{name}: {trace:?}");

            assert_eq!(trace.handoffs.len(), 1, "{name}: {trace:?}");
            let handoff = &trace.handoffs[0];
            assert!(!handoff.handoff_id.is_empty(), "{name}: missing handoff id");
            assert!(
                handoff_ids.insert(handoff.handoff_id.clone()),
                "{name}: duplicate handoff_id {}",
                handoff.handoff_id
            );
            assert_eq!(handoff.workflow_run_id, run.workflow_run_id, "{name}");
            assert_eq!(handoff.step_index, 0, "{name}: {handoff:?}");
            assert_eq!(handoff.generation, 1, "{name}: {handoff:?}");
            assert_eq!(handoff.kind, kind.wire_value(), "{name}: {handoff:?}");
            assert!(handoff.result.is_none(), "{name}: {handoff:?}");
            let goal = handoff.goal.as_ref().expect("handoff goal payload");
            assert_eq!(goal.get("kind"), step.get("kind"), "{name}: {goal}");
            assert_eq!(goal.get("stepName"), step.get("stepName"), "{name}: {goal}");
            assert_eq!(
                goal.get("goalPrompt"),
                step.get("goalPrompt"),
                "{name}: {goal}"
            );
            assert!(goal.get("repoId").is_none(), "{name}: {goal}");
            assert!(goal.get("taskSummary").is_none(), "{name}: {goal}");

            if *kind == WorkflowStepKind::Review {
                assert_eq!(
                    trace.workflow_run.status, "WAITING_HANDOFF",
                    "{name}: review must wait before approval: {trace:?}"
                );
                assert_eq!(
                    handoff.state, "dispatched",
                    "{name}: review handoff must stay dispatched before approval: {handoff:?}"
                );
                assert_eq!(trace.steps.len(), 1, "{name}: {trace:?}");
            } else {
                assert!(
                    matches!(
                        trace.workflow_run.status.as_str(),
                        "WAITING_HANDOFF" | "FAILED" | "NEEDS_YOU"
                    ),
                    "{name}: unexpected isolated ai status: {trace:?}"
                );
                assert!(
                    matches!(handoff.state.as_str(), "dispatched" | "superseded"),
                    "{name}: unexpected ai handoff state: {handoff:?}"
                );
                assert!(!trace.steps.is_empty(), "{name}: {trace:?}");
                ai_run_handoff = Some((
                    run.workflow_run_id.clone(),
                    handoff.handoff_id.clone(),
                    handoff.generation,
                ));
            }

            assert_eq!(trace.steps[0].attempt, 1, "{name}: {trace:?}");
            assert_eq!(
                trace.steps[0].status, "waiting_handoff",
                "{name}: {trace:?}"
            );
            assert_eq!(
                trace.steps[0].step_name,
                step["stepName"].as_str().unwrap_or_default(),
                "{name}: {trace:?}"
            );
            for step_row in &trace.steps {
                assert_eq!(step_row.workflow_run_id, run.workflow_run_id, "{name}");
                assert_eq!(step_row.step_index, 0, "{name}: {step_row:?}");
                assert_eq!(step_row.kind, kind.wire_value(), "{name}: {step_row:?}");
                assert_eq!(step_row.llm_calls, 0, "{name}: {step_row:?}");
                assert_ne!(step_row.status, "succeeded", "{name}: {step_row:?}");
            }

            started_runs.push((
                *kind,
                workflow_id.clone(),
                run.workflow_run_id,
                name.clone(),
            ));
        }

        let (ai_run_id, ai_handoff_id, ai_generation) =
            ai_run_handoff.expect("ai handoff must be recorded");
        let ai_complete_error = client
            .complete_workflow_handoff(
                &ai_run_id,
                &ai_handoff_id,
                serde_json::json!({
                    "approved": true,
                    "generation": ai_generation,
                }),
            )
            .await
            .expect_err("external ai handoff completion must be rejected");
        let desk_protocol::DeskError::HttpStatus { status, .. } = &ai_complete_error else {
            panic!("ai complete: {ai_complete_error}");
        };
        assert_eq!(*status, 403, "{ai_complete_error}");
        assert_eq!(
            ai_complete_error.api_error_code().as_deref(),
            Some("workflow_model_completion_forbidden"),
            "{ai_complete_error}"
        );

        let delegate_workflow_id = saved
            .iter()
            .find_map(|(kind, workflow_id, ..)| {
                (*kind == WorkflowStepKind::DelegateAf).then_some(workflow_id.as_str())
            })
            .expect("delegate_af workflow saved");

        let definitions = client
            .list_bot_workflows(&bot.bot_id)
            .await
            .expect("read workflow definitions");
        assert_eq!(definitions.len(), saved.len());
        for (kind, workflow_id, name, step) in &saved {
            let stored = definitions
                .iter()
                .find(|definition| definition.workflow_id == *workflow_id)
                .expect("saved workflow must be listed");
            assert_eq!(&stored.name, name);
            assert_eq!(stored.bot_id, bot.bot_id);
            assert_eq!(stored.definition.steps.len(), 1);
            for key in ["kind", "stepName", "goalPrompt", "repoId", "taskSummary"] {
                assert_eq!(
                    stored.definition.steps[0].get(key),
                    step.get(key),
                    "{name}: {key}"
                );
            }
            if *kind == WorkflowStepKind::DelegateAf {
                assert!(stored.definition.steps[0].get("repoId").is_some(), "{name}");
                assert!(
                    stored.definition.steps[0].get("taskSummary").is_some(),
                    "{name}"
                );
                assert!(
                    stored.definition.steps[0].get("goalPrompt").is_none(),
                    "{name}"
                );
            } else {
                assert!(
                    stored.definition.steps[0].get("goalPrompt").is_some(),
                    "{name}"
                );
                assert!(stored.definition.steps[0].get("repoId").is_none(), "{name}");
                assert!(
                    stored.definition.steps[0].get("taskSummary").is_none(),
                    "{name}"
                );
            }
        }

        let runs = client.list_workflow_runs().await.expect("list runs");
        assert_eq!(runs.len(), started_runs.len(), "unexpected runs: {runs:?}");
        assert!(
            runs.iter()
                .all(|run| run.workflow_id != delegate_workflow_id),
            "delegate_af must stay distinct and unstarted: {runs:?}"
        );
        for (kind, workflow_id, run_id, name) in &started_runs {
            let listed = runs
                .iter()
                .find(|run| run.workflow_run_id == *run_id)
                .expect("started run must be listed");
            assert_eq!(&listed.workflow_id, workflow_id, "{name}");
            assert_eq!(listed.bot_id, bot.bot_id, "{name}");
            assert_eq!(listed.step_count, 1, "{name}: {listed:?}");
            assert_eq!(listed.completed_steps, 0, "{name}: {listed:?}");
            assert_eq!(listed.current_step_index, 0, "{name}: {listed:?}");
            assert_ne!(listed.status, "SUCCEEDED", "{name}: {listed:?}");
            if *kind == WorkflowStepKind::Review {
                assert_eq!(listed.status, "WAITING_HANDOFF", "{name}: {listed:?}");
            } else {
                assert!(
                    matches!(
                        listed.status.as_str(),
                        "WAITING_HANDOFF" | "FAILED" | "NEEDS_YOU"
                    ),
                    "{name}: {listed:?}"
                );
            }
        }
    });
}

#[test]
fn real_server_answers_bulk_dismiss_with_the_shape_the_app_reads() {
    let srv = spawn_real_server("inbox");
    let rt = current_thread_runtime();
    let client = desk_client(&srv);
    rt.block_on(async {
        client.complete_setup().await.expect("complete setup");
        let answer = client
            .dismiss_inbox_items(
                vec!["af:run-1:hold".to_string(), "inbox-not-there".to_string()],
                None,
            )
            .await
            .expect("POST /api/inbox/dismiss");
        assert_eq!(answer.updated, 0);
        assert_eq!(
            answer.skipped_af_ids,
            Some(vec!["af:run-1:hold".to_string()])
        );
    });
}
