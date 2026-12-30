#![forbid(unsafe_code)]

#[path = "../src/test_server_bin.rs"]
mod test_server_bin;

use std::collections::BTreeMap;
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
        .env("AFDESK_TEST", "1")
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

        let mut started = Vec::new();
        for (kind, workflow_id, name, _) in saved
            .iter()
            .filter(|(kind, ..)| *kind != WorkflowStepKind::DelegateAf)
        {
            let run = client
                .run_bot_workflow(&bot.bot_id, workflow_id)
                .await
                .expect("start workflow");
            assert_eq!(&run.workflow_id, workflow_id, "{name}");
            assert_eq!(run.bot_id, bot.bot_id, "{name}");
            assert_eq!(run.status, "WAITING_HANDOFF", "{name}");
            assert_eq!((run.step_count, run.completed_steps), (1, 0), "{name}");
            let trace = client
                .get_workflow_run_steps(&run.workflow_run_id)
                .await
                .expect("read workflow handoff");
            let [handoff] = trace.handoffs.as_slice() else {
                panic!("{name}: expected one handoff, got {:?}", trace.handoffs);
            };
            assert_eq!(handoff.workflow_run_id, run.workflow_run_id, "{name}");
            assert_eq!(handoff.kind, kind.wire_value(), "{name}");
            assert_eq!(handoff.step_index, 0, "{name}");
            if *kind == WorkflowStepKind::Review {
                assert_eq!(trace.workflow_run.status, "WAITING_HANDOFF", "{name}");
                assert_eq!(handoff.state, "dispatched", "{name}");
                assert!(handoff.result.is_none(), "{name}");
            }
            started.push(run.workflow_run_id);
        }

        let definitions = client
            .list_bot_workflows(&bot.bot_id)
            .await
            .expect("read workflow definitions");
        assert_eq!(definitions.len(), saved.len());
        for (_, workflow_id, name, step) in &saved {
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
        }

        let runs = client.list_workflow_runs().await.expect("list runs");
        assert_eq!(runs.len(), 2, "{runs:?}");
        for run in runs {
            assert!(started.contains(&run.workflow_run_id), "{run:?}");
            assert_eq!(run.completed_steps, 0, "{run:?}");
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
