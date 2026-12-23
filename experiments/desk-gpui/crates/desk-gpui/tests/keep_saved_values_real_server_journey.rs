#[path = "support/kept_values_server.rs"]
mod kept_values_server;

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{
    CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, DeskClient, DeskConfig,
    HostMode, WorkflowDefinitionRecord,
};
use gpui::{App, AppContext, Application, AsyncApp, Entity};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use self::kept_values_server::{Direct, RealServer, Relay, TOKEN};
use crate::agent_config_pane::AgentConfigPane;
use crate::backend::{BackendController, BackendMsg};
use crate::composer::ComposerBuffer;
use crate::features::workflows::workflow_modal::WorkflowModal;
use crate::reports_pane::{ReportsPane, ReportsPaneCallbacks};

const BOT: &str = "bot-keep-values";

struct Desk {
    backend: Arc<BackendController>,
    from_backend: async_channel::Receiver<BackendMsg>,
    client: DeskClient,
    runtime: Arc<Runtime>,
    server: Direct,
    relay: Relay,
    lost: Vec<String>,
}

impl Desk {
    fn judge(&mut self, what: &str, before: &Value, after: &Value) {
        if before == after {
            println!("KEPT {what}");
        } else {
            println!("LOST {what}\n  before {before}\n  after  {after}");
            self.lost.push(what.to_string());
        }
    }

    async fn answer<T>(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        mut pick: impl FnMut(BackendMsg) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            while let Ok(message) = self.from_backend.try_recv() {
                if let Some(found) = message.for_connection(0).and_then(&mut pick) {
                    return found;
                }
            }
            assert!(Instant::now() < deadline, "no answer for {what}");
            pause(cx).await;
        }
    }

    fn workflow(&self, id: &str) -> Value {
        self.server
            .ok("GET", &format!("/api/bots/{BOT}/workflows/{id}"), None)["workflow"]
            .clone()
    }

    fn seed_workflow(&self, name: &str, trigger: Value, steps: Value) -> String {
        self.server.ok(
            "POST",
            &format!("/api/bots/{BOT}/workflows"),
            Some(&json!({
                "name": name,
                "description": "그대로 둘 설명",
                "enabled": true,
                "trigger": trigger,
                "skillIds": ["skill-not-in-the-app"],
                "steps": steps,
            })),
        )["workflow"]["workflowId"]
            .as_str()
            .expect("workflow id")
            .to_string()
    }

    fn stored_workflow(&self, id: &str) -> WorkflowDefinitionRecord {
        self.runtime
            .block_on(self.client.list_bot_workflows(BOT))
            .expect("list workflows")
            .into_iter()
            .find(|record| record.workflow_id == id)
            .expect("seeded workflow")
    }

    fn mcp_entries(&self, project: &str) -> Value {
        self.server.ok(
            "GET",
            &format!("/api/agent-config/mcp?projectId={project}"),
            None,
        )["servers"]
            .clone()
    }

    fn usage_settings(&self) -> Value {
        self.server.ok("GET", "/api/usage/settings", None)["settings"].clone()
    }
}

async fn pause(cx: &mut AsyncApp) {
    cx.background_executor()
        .timer(Duration::from_millis(20))
        .await;
}

async fn until(cx: &mut AsyncApp, what: &str, mut ready: impl FnMut(&mut AsyncApp) -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while !ready(cx) {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        pause(cx).await;
    }
}

fn workflow_capabilities() -> Capabilities {
    Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: [
            CapabilityId::BotsWorkflowHandoffSteps,
            CapabilityId::BotsWorkflowTriggersSkills,
        ]
        .into_iter()
        .map(|id| (id.id().to_string(), CapabilityState::Available))
        .collect::<BTreeMap<_, _>>(),
    }
}

fn check_step(name: &str) -> Value {
    json!({
        "kind": "check", "stepName": name, "outputKey": name,
        "predicate": {"stateKey": "ready", "op": "equals", "expected": true}
    })
}

fn ask_step(name: &str) -> Value {
    json!({
        "kind": "ask_owner", "stepName": name, "outputKey": name,
        "question": format!("{name} 를 할까요?")
    })
}

fn typed(text: &str) -> ComposerBuffer {
    let mut buffer = ComposerBuffer::new();
    buffer.replace_text_in_range(None, text);
    buffer
}

fn apart_from_the_name(mut workflow: Value) -> Value {
    for part in [Some("definition"), None] {
        let fields = match part {
            Some(part) => workflow.get_mut(part),
            None => Some(&mut workflow),
        };
        if let Some(fields) = fields.and_then(Value::as_object_mut) {
            for key in ["name", "version", "definitionSha256", "updatedAt"] {
                fields.remove(key);
            }
        }
    }
    workflow
}

async fn save_workflow(cx: &mut AsyncApp, desk: &Desk, modal: &Entity<WorkflowModal>) {
    modal
        .update(cx, |modal, cx| modal.submit(cx))
        .expect("save the workflow");
    let refused = modal
        .read_with(cx, |modal, _| modal.state.error_message.clone())
        .expect("read the workflow window");
    assert_eq!(refused, None, "the workflow was not sent");
    let saved = desk
        .answer(cx, "the workflow save", |message| match message {
            BackendMsg::WorkflowSaved(result) => Some(result),
            _ => None,
        })
        .await;
    modal
        .update(cx, |modal, _| modal.state.submitting = false)
        .expect("finish the save");
    saved.expect("the server saves the workflow");
}

async fn renaming_a_workflow(cx: &mut AsyncApp, desk: &mut Desk, modal: &Entity<WorkflowModal>) {
    let kept_step = json!({
        "kind": "ask_owner", "stepName": "first", "outputKey": "first",
        "question": "띄어쓰기도 그대로 둘까요?  ", "futureStepField": {"kept": true}
    });
    for (what, trigger, first_step, hold) in [
        (
            "workflow step contents",
            json!({"type": "manual"}),
            kept_step,
            HostMode::Normal,
        ),
        (
            "workflow event trigger",
            json!({"type": "event", "event": "github.release.published"}),
            ask_step("first"),
            HostMode::Normal,
        ),
        (
            "workflow watch trigger",
            json!({"type": "watch", "watchId": "watch-release-page"}),
            ask_step("first"),
            HostMode::Normal,
        ),
        (
            "workflow schedule timezone",
            json!({"type": "schedule", "cron": "30 7 * * 1", "timezone": "America/New_York"}),
            ask_step("first"),
            HostMode::Normal,
        ),
        (
            "workflow enabled while the host is held",
            json!({"type": "manual"}),
            ask_step("first"),
            HostMode::BootHold,
        ),
    ] {
        let id = desk.seed_workflow(what, trigger, json!([first_step, check_step("last")]));
        let before = desk.workflow(&id);
        let record = desk.stored_workflow(&id);
        modal
            .update(cx, |modal, _| {
                modal
                    .state
                    .reset_for_bot(BOT.to_string(), Some(&record), hold, false);
                modal.state.name_composer = typed(&format!("{what} 2"));
            })
            .expect("rename the workflow");
        save_workflow(cx, desk, modal).await;
        let after = desk.workflow(&id);
        assert_eq!(after["name"], format!("{what} 2"), "the new name is saved");
        desk.judge(
            what,
            &apart_from_the_name(before),
            &apart_from_the_name(after),
        );
    }
}

fn branch_goals(workflow: &Value) -> Value {
    let steps = workflow["definition"]["steps"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    let named = |target: &Value| {
        target
            .as_u64()
            .and_then(|index| steps.get(usize::try_from(index).ok()?))
            .map_or(json!("end"), |step| step["stepName"].clone())
    };
    steps
        .iter()
        .find(|step| step["kind"] == "decide_rule")
        .map(|step| {
            json!({
                "then": named(&step["thenNextIndex"]),
                "else": named(&step["elseNextIndex"]),
            })
        })
        .unwrap_or_default()
}

async fn reordering_workflow_steps(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    modal: &Entity<WorkflowModal>,
) {
    let decide = json!({
        "kind": "decide_rule", "stepName": "decide",
        "predicate": {"stateKey": "ready", "op": "equals", "expected": true},
        "thenNextIndex": 2, "elseNextIndex": 3
    });
    let changes: [(&str, fn(&mut WorkflowModal)); 2] = [
        ("branches after moving a step", |modal| {
            modal.state.move_step(2, 1)
        }),
        ("branches after removing a step", |modal| {
            modal.state.remove_step(0)
        }),
    ];
    for (what, change) in changes {
        let id = desk.seed_workflow(
            what,
            json!({"type": "manual"}),
            json!([ask_step("start"), decide, ask_step("yes"), ask_step("no")]),
        );
        let before = desk.workflow(&id);
        let record = desk.stored_workflow(&id);
        modal
            .update(cx, |modal, _| {
                modal
                    .state
                    .reset_for_bot(BOT.to_string(), Some(&record), HostMode::Normal, false);
                change(modal);
            })
            .expect("change the steps");
        save_workflow(cx, desk, modal).await;
        let after = desk.workflow(&id);
        desk.judge(what, &branch_goals(&before), &branch_goals(&after));
    }
}

async fn switching_the_bot_browser(cx: &mut AsyncApp, desk: &mut Desk) {
    let path = format!("/api/bots/{BOT}/capabilities");
    for (capability, scope) in [
        ("qa.read", json!({"projectIds": ["proj-a"]})),
        (
            "browser.read",
            json!({"enabled": true, "publicSites": [{"siteId": "docs"}]}),
        ),
    ] {
        desk.server.ok(
            "PUT",
            &path,
            Some(&json!({"capability": capability, "scope": scope})),
        );
    }
    let before = desk.server.ok("GET", &path, None);
    for (what, readable) in [
        ("bot permissions when the bot cannot be read", false),
        ("bot permissions when the bot can be read", true),
    ] {
        if !readable {
            desk.relay.refuse("GET", &format!("/api/bots/{BOT}"));
        }
        desk.backend
            .update_bot_browser_capabilities(BOT.to_string(), true, true);
        let said = desk
            .answer(cx, "the browser permission", |message| match message {
                BackendMsg::BotsActionResult(result) => Some(result),
                _ => None,
            })
            .await;
        desk.relay.allow_all();
        let after = desk.server.ok("GET", &path, None);
        desk.judge(what, &before, &after);
        println!("NOT_SAVED browser.interact: the app said {said:?}, the server has {after}");
    }
}

fn reports_callbacks(backend: &Arc<BackendController>) -> ReportsPaneCallbacks {
    let (load, save) = (Arc::clone(backend), Arc::clone(backend));
    ReportsPaneCallbacks {
        on_load_report: Arc::new(|_, _| {}),
        on_load_breakdown: Arc::new(|_, _| {}),
        on_load_limits: Arc::new(|| {}),
        on_load_budgets: Arc::new(|_| {}),
        on_load_settings: Arc::new(move || load.load_usage_settings()),
        on_save_settings: Arc::new(move |settings| save.save_usage_settings(settings)),
        on_load_session: Arc::new(|_, _, _| {}),
        on_load_project: Arc::new(|_| {}),
        on_export_csv: Arc::new(|_| {}),
        on_open_session: Arc::new(|_| {}),
        on_back_to_settings: Arc::new(|| {}),
    }
}

async fn settle_usage(cx: &mut AsyncApp, desk: &Desk, pane: &Entity<ReportsPane>) {
    let (saved, result) = desk
        .answer(cx, "the usage settings", |message| match message {
            BackendMsg::UsageSettingsLoaded { saved, result } => Some((saved, result)),
            _ => None,
        })
        .await;
    pane.update(cx, |pane, cx| pane.apply_settings_result(result, saved, cx))
        .expect("show the usage settings");
}

async fn saving_usage_settings(cx: &mut AsyncApp, desk: &mut Desk) {
    let stored = json!({
        "timezone": "America/New_York",
        "rateLimitWarnPercent": 70,
        "budgets": [{
            "id": "budget-kept", "projectId": null, "period": "monthly", "limitUsd": 40.5,
            "warnAtPercent": 60, "enabled": true, "futureBudgetField": "kept"
        }],
        "prices": [{
            "provider": "provider-not-known-yet", "model": "model-not-known-yet",
            "inputPerMTok": 1.25, "outputPerMTok": 2.5, "futurePriceField": 3
        }],
        "futureSetting": {"kept": true}
    });
    for (what, loaded) in [
        ("usage settings when they were never read", false),
        ("usage settings after they were read", true),
    ] {
        desk.server.ok("PUT", "/api/usage/settings", Some(&stored));
        let mut before = desk.usage_settings();
        let pane = cx
            .new(|cx| ReportsPane::new(cx, reports_callbacks(&desk.backend)))
            .expect("open the usage screen");
        if loaded {
            desk.backend.load_usage_settings();
            settle_usage(cx, desk, &pane).await;
        }
        pane.update(cx, |pane, cx| {
            pane.rate_warn_input = typed("90");
            pane.save_rate_limit_warn_percent(cx);
        })
        .expect("save the warning percent");
        settle_usage(cx, desk, &pane).await;
        let after = desk.usage_settings();
        assert_eq!(after["rateLimitWarnPercent"], 90, "the new value is saved");
        before["rateLimitWarnPercent"] = json!(90);
        desk.judge(what, &before, &after);
    }
}

async fn idle_config(cx: &mut AsyncApp, pane: &Entity<AgentConfigPane>) {
    until(cx, "the settings screen to finish", |cx| {
        pane.read_with(cx, |pane, _| !pane.loading && !pane.busy)
            .expect("read the settings screen")
    })
    .await;
}

fn mcp_entry<'a>(entries: &'a Value, name: &str) -> &'a Value {
    entries
        .as_array()
        .and_then(|entries| entries.iter().find(|entry| entry["name"] == name))
        .unwrap_or(&Value::Null)
}

async fn saving_an_mcp_server(cx: &mut AsyncApp, desk: &mut Desk, pane: &Entity<AgentConfigPane>) {
    for (provider, scope, project, name, spec) in [
        (
            "claude",
            "user",
            None,
            "files",
            json!({
                "type": "stdio", "command": "old-command", "args": ["--root", "/My Folder"],
                "env": {"TOKEN": "kept"}, "cwd": "/kept", "futureSpecField": 1
            }),
        ),
        (
            "codex",
            "user",
            None,
            "docs",
            json!({"type": "http", "url": "https://docs.example", "headers": {"X-Key": "kept"}}),
        ),
        (
            "claude",
            "project",
            Some("proj-other"),
            "only-in-another-project",
            json!({"type": "stdio", "command": "kept"}),
        ),
    ] {
        desk.server.ok(
            "PUT",
            "/api/agent-config/mcp",
            Some(&json!({
                "provider": provider, "scope": scope, "projectId": project,
                "name": name, "spec": spec
            })),
        );
    }
    let before = desk.mcp_entries("proj-other");
    pane.update(cx, |pane, cx| pane.reload_all(cx))
        .expect("load the MCP servers");
    idle_config(cx, pane).await;
    pane.update(cx, |pane, cx| {
        let item = pane
            .mcp_servers
            .iter()
            .find(|item| item.name == "files")
            .cloned()
            .expect("the seeded MCP server is listed");
        pane.edit_mcp_server(&item, cx);
        pane.mcp_target = typed("new-command");
        pane.save_mcp_server(cx);
    })
    .expect("save the MCP server");
    idle_config(cx, pane).await;
    let after = desk.mcp_entries("proj-other");
    let mut expected = mcp_entry(&before, "files").clone();
    expected["spec"]["command"] = json!("new-command");
    desk.judge(
        "the rest of the edited MCP server",
        &expected,
        mcp_entry(&after, "files"),
    );
    for name in ["docs", "only-in-another-project"] {
        desk.judge(
            &format!("MCP server {name}"),
            mcp_entry(&before, name),
            mcp_entry(&after, name),
        );
    }
}

async fn leaving_an_unsaved_file(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
) {
    let written = "저장하지 않은 글";
    pane.update(cx, |pane, cx| {
        pane.choose_file("agentflow".to_string(), "INSTRUCTIONS.md".to_string(), cx);
    })
    .expect("open the shared instructions");
    until(cx, "the shared instructions", |cx| {
        pane.read_with(cx, |pane, _| {
            pane.loaded_file
                .as_ref()
                .is_some_and(|file| file.path == "INSTRUCTIONS.md")
        })
        .expect("read the settings screen")
    })
    .await;
    let other = pane
        .read_with(cx, |pane, _| {
            pane.files
                .iter()
                .find(|file| file.path != "INSTRUCTIONS.md")
                .map(|file| (file.root.clone(), file.path.clone()))
        })
        .expect("read the file list")
        .expect("another file is listed");
    pane.update(cx, |pane, cx| {
        pane.file_draft = typed(written);
        pane.choose_file(other.0.clone(), other.1.clone(), cx);
    })
    .expect("press another file");
    let deadline = Instant::now() + Duration::from_secs(3);
    let mut now = written.to_string();
    while now == written && Instant::now() < deadline {
        pause(cx).await;
        now = pane
            .read_with(cx, |pane, _| pane.file_draft.text().to_string())
            .expect("read the draft");
    }
    desk.judge(
        "text written in a settings file",
        &json!(written),
        &json!(now),
    );
}

pub fn run() {
    let server = RealServer::start();
    let direct = server.direct();
    let relay = server.relay();
    let server = Arc::new(Mutex::new(Some(server)));
    let panicked = Arc::clone(&server);
    let show_panic = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        show_panic(info);
        if let Ok(mut server) = panicked.lock() {
            drop(server.take());
        }
        std::process::exit(1);
    }));

    direct.ok(
        "POST",
        "/api/bots",
        Some(&json!({
            "botId": BOT, "slug": BOT, "displayName": BOT, "role": "assistant"
        })),
    );
    let runtime = Arc::new(Runtime::new().expect("tokio runtime"));
    let client = DeskClient::new(DeskConfig::new(&relay.url, TOKEN).expect("client config"))
        .expect("connect the client");
    let (to_app, from_backend) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), to_app));
    *backend.client_slot.lock().expect("client slot") = Some(client.clone());

    Application::new().run(move |cx: &mut App| {
        let save = Arc::clone(&backend);
        let modal = cx.new(|cx| {
            let mut modal = WorkflowModal::new(
                cx,
                Arc::new(move |payload| save.save_bot_workflow(payload)),
                Arc::new(|| {}),
            );
            modal.state.set_capabilities(Some(workflow_capabilities()));
            modal
        });
        let config = cx.new(|cx| {
            let mut pane = AgentConfigPane::new(cx);
            pane.set_backend_context(backend.shared_client_slot(), Arc::clone(&runtime), cx);
            pane
        });
        let mut desk = Desk {
            backend,
            from_backend,
            client,
            runtime,
            server: direct,
            relay,
            lost: Vec::new(),
        };
        cx.spawn(async move |cx| {
            renaming_a_workflow(cx, &mut desk, &modal).await;
            reordering_workflow_steps(cx, &mut desk, &modal).await;
            switching_the_bot_browser(cx, &mut desk).await;
            saving_usage_settings(cx, &mut desk).await;
            idle_config(cx, &config).await;
            saving_an_mcp_server(cx, &mut desk, &config).await;
            leaving_an_unsaved_file(cx, &mut desk, &config).await;
            assert!(desk.lost.is_empty(), "values were lost: {:#?}", desk.lost);
            println!("keep_saved_values_real_server_journey: PASSED");
            drop(server.lock().expect("server").take());
            std::process::exit(0);
        })
        .detach();
    });
}
