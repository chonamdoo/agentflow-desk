mod kept_values_server {
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::{TcpListener, TcpStream};
    use std::path::PathBuf;
    use std::process::{Child, Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::{Value, json};

    pub const TOKEN: &str = "gpui-keep-saved-values-token-0123456789";

    pub struct RealServer {
        child: Child,
        root: PathBuf,
        address: String,
    }

    impl Drop for RealServer {
        fn drop(&mut self) {
            let _ = self.child.kill();
            let _ = self.child.wait();
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }

    impl RealServer {
        pub fn start() -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("clock")
                .as_nanos();
            let root = std::env::temp_dir().join(format!(
                "af-gpui-keep-values-{}-{nanos}",
                std::process::id()
            ));
            let [home, lock, data, bin] =
                ["home", "lock", "data", "bin"].map(|name| root.join(name));
            for dir in [&home, &lock, &data, &bin] {
                std::fs::create_dir_all(dir).expect("mkdir");
            }
            let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
                .env("HOME", &home)
                .env("AFDESK_HOME", &home)
                .env("AFDESK_TEST", "1")
                .env("AFDESK_ISOLATED_BIN_DIR", &bin)
                .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
                .env("AFDESK_TOKEN", TOKEN)
                .env_remove("AFDESK_B_OFF")
                .args(["--host", "127.0.0.1", "--port", "0"])
                .arg("--lock-home")
                .arg(&lock)
                .arg("--data-dir")
                .arg(&data)
                .arg("--migrations-dir")
                .arg(crate::test_server_bin::migrations_dir())
                .stdout(Stdio::piped())
                .stderr(Stdio::null())
                .spawn()
                .expect("spawn af-desk-server");
            let stdout = child.stdout.take().expect("server stdout");
            let mut server = Self {
                child,
                root,
                address: String::new(),
            };
            server.address = BufReader::new(stdout)
                .lines()
                .take(40)
                .map(|line| line.expect("read ready line"))
                .find_map(|line| {
                    let ready: Value = serde_json::from_str(line.trim()).ok()?;
                    (ready["ready"] == true).then(|| ready["url"].as_str().map(str::to_string))?
                })
                .expect("af-desk-server ready JSON")
                .trim_start_matches("http://")
                .trim_end_matches('/')
                .to_string();
            server
        }

        pub fn home_dir(&self) -> PathBuf {
            self.root.join("home")
        }

        pub fn folder(&self, name: &str) -> PathBuf {
            let folder = self.root.join(name);
            std::fs::create_dir_all(&folder).expect("make a project folder");
            folder
        }

        pub fn add_conversation(&self, id: &str, project: &str, provider: &str) {
            let output = Command::new("sqlite3")
                .args(["-cmd", ".timeout 5000"])
                .arg(self.root.join("data/agentflow.db"))
                .arg(format!(
                    "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, created_at, updated_at) VALUES ('{id}', '{project}', 'agent', '{{\"kind\":\"human\"}}', 'work', '{id}', '{{}}', '{id}', '{provider}', 'supervised', 0, 'idle', '{}', '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z');",
                    self.folder("project").display()
                ))
                .output()
                .expect("run sqlite3");
            assert!(
                output.status.success(),
                "add a conversation: {}",
                String::from_utf8_lossy(&output.stderr)
            );
        }

        pub fn direct(&self) -> Direct {
            Direct(self.address.clone())
        }

        pub fn relay(&self) -> Relay {
            let listener = TcpListener::bind("127.0.0.1:0").expect("bind relay");
            let url = format!("http://{}", listener.local_addr().expect("relay address"));
            let refused = Arc::new(Mutex::new(None));
            let rule = Arc::clone(&refused);
            let upstream = self.address.clone();
            std::thread::spawn(move || {
                for stream in listener.incoming().flatten() {
                    let (rule, upstream) = (Arc::clone(&rule), upstream.clone());
                    std::thread::spawn(move || {
                        let _ = pass_on(stream, &upstream, &rule);
                    });
                }
            });
            Relay { url, refused }
        }
    }

    #[derive(Clone)]
    pub struct Direct(String);

    impl Direct {
        pub fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
            let payload = body.map(Value::to_string).unwrap_or_default();
            let mut stream = TcpStream::connect(&self.0).expect("connect to the server");
            write!(
                stream,
                "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
                self.0,
                payload.len()
            )
            .expect("send request");
            let mut response = String::new();
            stream.read_to_string(&mut response).expect("read response");
            let (head, body) = response.split_once("\r\n\r\n").expect("response head");
            let status = head
                .split_whitespace()
                .nth(1)
                .and_then(|code| code.parse().ok())
                .expect("response status");
            (status, serde_json::from_str(body).unwrap_or(Value::Null))
        }

        pub fn ok(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
            let (status, reply) = self.ask(method, path, body);
            assert!(
                (200..300).contains(&status),
                "{method} {path} answered {status}: {reply}"
            );
            reply
        }
    }

    type RefusedRequest = Arc<Mutex<Option<(String, String)>>>;

    #[derive(Clone)]
    pub struct Relay {
        pub url: String,
        refused: RefusedRequest,
    }

    impl Relay {
        pub fn refuse(&self, method: &str, path: &str) {
            *self.refused.lock().expect("relay rule") =
                Some((method.to_string(), path.to_string()));
        }

        pub fn allow_all(&self) {
            *self.refused.lock().expect("relay rule") = None;
        }
    }

    fn pass_on(
        mut client: TcpStream,
        upstream: &str,
        rule: &RefusedRequest,
    ) -> std::io::Result<()> {
        let mut head = Vec::new();
        let mut byte = [0_u8; 1];
        while !head.ends_with(b"\r\n\r\n") {
            if client.read(&mut byte)? == 0 {
                return Ok(());
            }
            head.push(byte[0]);
        }
        let head = String::from_utf8_lossy(&head).to_string();
        let mut lines = head.lines();
        let first = lines.next().unwrap_or_default().to_string();
        let mut words = first.split_whitespace();
        let method = words.next().unwrap_or_default().to_string();
        let target = words.next().unwrap_or_default();
        let path = target.split('?').next().unwrap_or_default().to_string();
        let headers: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
        let named = |line: &str, name: &str| {
            line.split_once(':')
                .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
        };
        let length = headers
            .iter()
            .find(|line| named(line, "content-length"))
            .and_then(|line| line.split_once(':'))
            .and_then(|(_, value)| value.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = vec![0_u8; length];
        client.read_exact(&mut body)?;
        if rule.lock().expect("relay rule").as_ref() == Some(&(method, path)) {
            let reply = json!({"error": {"code": "unreachable", "message": "잠시 읽을 수 없음"}});
            let reply = reply.to_string();
            return write!(
                client,
                "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            );
        }
        let mut server = TcpStream::connect(upstream)?;
        write!(
            server,
            "{first}\r\nHost: {upstream}\r\nConnection: close\r\n"
        )?;
        for line in headers
            .into_iter()
            .filter(|line| !named(line, "host") && !named(line, "connection"))
        {
            write!(server, "{line}\r\n")?;
        }
        write!(server, "\r\n")?;
        server.write_all(&body)?;
        std::io::copy(&mut server, &mut client)?;
        Ok(())
    }
}

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use clap::Parser;
use desk_protocol::{
    AgentConfigMcpResponse, AppliedEvent, CAPABILITIES_SCHEMA, Capabilities, CapabilityId,
    CapabilityState, ConnectionState, DeskClient, DeskConfig, DeskState, HostMode,
    ProviderRegistry, RawEventEnvelope, Snapshot, WorkflowDefinitionRecord, WorkflowStepKind,
    apply_domain_event,
};
use gpui::{App, AppContext, Application, AsyncApp, Entity, WindowOptions};
use serde_json::{Value, json};
use tokio::runtime::Runtime;

use self::kept_values_server::{Direct, RealServer, Relay, TOKEN};
use super::bot_write_scope_real_server_journey::test_callbacks;
use crate::DeskApp;
use crate::agent_config_pane::AgentConfigPane;
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::bots_pane::BotsPane;
use crate::cli::Args;
use crate::composer::ComposerBuffer;
use crate::factory_incidents_pane::FactoryIncidentsPane;
use crate::features::workflows::workflow_modal::WorkflowModal;
use crate::reports_pane::{ReportsPane, ReportsPaneCallbacks};
use crate::ui_components::factory_stop::FactoryStopControl;

const BOT: &str = "bot-keep-values";
const PROJECT: &str = "proj-keep-values";
const PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];

fn conversation_with(provider: &str) -> String {
    format!("conversation-with-{provider}")
}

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

    fn expect(&mut self, what: &str, holds: bool) {
        self.judge(what, &json!(true), &json!(holds));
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

    fn mcp_used_by(&self, provider: &str) -> BTreeMap<String, Value> {
        let id = conversation_with(provider);
        self.server.ok(
            "GET",
            &format!("/api/sessions/{id}/agent-config/loaded"),
            None,
        )["mcpServers"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .into_iter()
            .map(|entry| {
                let name = entry["name"].as_str().unwrap_or_default().to_string();
                (name, entry["spec"].clone())
            })
            .collect()
    }

    fn usage_settings(&self) -> Value {
        self.server.ok("GET", "/api/usage/settings", None)["settings"].clone()
    }

    fn sub_agents(&self) -> Value {
        self.server.ok("GET", &format!("/api/bots/{BOT}"), None)["bot"]["subagentConfig"].clone()
    }

    fn set_sub_agents(&self, config: &Value) {
        self.server.ok(
            "PATCH",
            &format!("/api/bots/{BOT}"),
            Some(&json!({ "subagentConfig": config })),
        );
    }

    fn vision(&self) -> Value {
        self.server
            .ok("GET", &format!("/api/projects/{PROJECT}/vision"), None)["vision"]
            .clone()
    }

    fn set_vision(&self, text: &str) {
        self.server.ok(
            "PUT",
            &format!("/api/projects/{PROJECT}/vision"),
            Some(&json!({ "vision": text })),
        );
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
        ..Default::default()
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

async fn send_workflow(
    cx: &mut AsyncApp,
    desk: &Desk,
    modal: &Entity<WorkflowModal>,
) -> Result<(), String> {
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
    saved.map(|_| ())
}

async fn save_workflow(cx: &mut AsyncApp, desk: &Desk, modal: &Entity<WorkflowModal>) {
    send_workflow(cx, desk, modal)
        .await
        .expect("the server saves the workflow");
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
    type StepChange = (&'static str, fn(&mut WorkflowModal));
    let changes: [StepChange; 2] = [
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
            json!([
                ask_step("start"),
                decide.clone(),
                ask_step("yes"),
                ask_step("no")
            ]),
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

    let mut to_the_end = decide;
    to_the_end["elseNextIndex"] = json!(4);
    let id = desk.seed_workflow(
        "a branch to the end",
        json!({"type": "manual"}),
        json!([
            ask_step("start"),
            to_the_end,
            ask_step("yes"),
            ask_step("no")
        ]),
    );
    let record = desk.stored_workflow(&id);
    modal
        .update(cx, |modal, _| {
            modal
                .state
                .reset_for_bot(BOT.to_string(), Some(&record), HostMode::Normal, false);
            modal.state.add_step(WorkflowStepKind::Check);
        })
        .expect("add a check");
    let sent = send_workflow(cx, desk, modal).await;
    desk.judge("saving an added check", &json!(null), &json!(sent.err()));
    let steps = desk.workflow(&id)["definition"]["steps"].clone();
    desk.judge(
        "a branch to the end after adding a check",
        &json!([2, 4, "check"]),
        &json!([
            steps[1]["thenNextIndex"],
            steps[1]["elseNextIndex"],
            steps[4]["kind"]
        ]),
    );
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
    let kept = |permissions: Value| {
        permissions["capabilities"]
            .as_array()
            .and_then(|all| all.iter().find(|one| one["capability"] == "qa.read"))
            .cloned()
            .unwrap_or_default()
    };
    let before_all = desk.server.ok("GET", &path, None);
    let before = kept(before_all.clone());
    for (what, readable, read_enabled, interact_enabled) in [
        (
            "bot permissions when the bot cannot be read",
            false,
            false,
            false,
        ),
        ("bot permissions when the bot can be read", true, true, true),
    ] {
        if !readable {
            desk.relay.refuse("GET", &format!("/api/bots/{BOT}"));
        }
        desk.backend.update_bot_browser_capabilities(
            BOT.to_string(),
            read_enabled,
            interact_enabled,
        );
        let outcome = desk
            .answer(cx, "the browser permission", |message| match message {
                BackendMsg::BotsActionResult(res) => Some(res),
                _ => None,
            })
            .await;
        desk.relay.allow_all();
        let after_all = desk.server.ok("GET", &path, None);
        if !readable {
            desk.expect(
                "the reason when bot permissions cannot be read",
                matches!(&outcome, Err(msg) if !msg.trim().is_empty()),
            );
            desk.judge(what, &before_all, &after_all);
        } else {
            desk.expect("saving bot permissions after reading", outcome.is_ok());
            desk.judge(what, &before, &kept(after_all));
        }
    }
}

fn reports_callbacks(backend: &Arc<BackendController>) -> ReportsPaneCallbacks {
    let (load, save) = (Arc::clone(backend), Arc::clone(backend));
    ReportsPaneCallbacks {
        on_load_report: Arc::new(|_, _| {}),
        on_load_breakdown: Arc::new(|_, _| {}),
        on_load_limits: Arc::new(|| {}),
        on_load_budgets: Arc::new(|_, _| {}),
        on_load_settings: Arc::new(move |request_gen| load.load_usage_settings(request_gen)),
        on_save_settings: Arc::new(move |request_gen, edits| {
            save.save_usage_settings(request_gen, edits)
        }),
        on_load_session: Arc::new(|_, _, _| {}),
        on_load_project: Arc::new(|_, _| {}),
        on_export_csv: Arc::new(|_| {}),
        on_open_session: Arc::new(|_| {}),
        on_back_to_settings: Arc::new(|| {}),
    }
}

async fn settle_usage(cx: &mut AsyncApp, desk: &Desk, pane: &Entity<ReportsPane>) -> bool {
    let (request_gen, saved, result) = desk
        .answer(cx, "the usage settings", |message| match message {
            BackendMsg::UsageSettingsLoaded {
                request_gen,
                saved,
                result,
                ..
            } => Some((request_gen, saved, result)),
            _ => None,
        })
        .await;
    let refused = result.is_err();
    pane.update(cx, |pane, cx| {
        pane.apply_settings_result(request_gen, result, saved, cx)
    })
    .expect("show the usage settings");
    refused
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
            pane.update(cx, |pane, _| pane.request_settings())
                .expect("request the usage settings");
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

        desk.relay.refuse("GET", "/api/usage/settings");
        pane.update(cx, |pane, cx| {
            pane.rate_warn_input = typed("55");
            pane.save_rate_limit_warn_percent(cx);
        })
        .expect("save while the settings cannot be read");
        let refused = settle_usage(cx, desk, &pane).await;
        desk.relay.allow_all();
        desk.expect("the reason for an unread usage setting", refused);
        let after = desk.usage_settings();
        desk.judge("usage settings that could not be read", &before, &after);
        let typed_text = pane
            .read_with(cx, |pane, _| pane.rate_warn_input.text().to_string())
            .expect("read the warning percent");
        desk.expect("the typed usage value on the screen", typed_text == "55");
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
                "type": "stdio", "command": "old-command", "args": ["-c", "cd '/My Folder' && run\n"],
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

async fn mcp_error(cx: &mut AsyncApp, pane: &Entity<AgentConfigPane>) -> Option<String> {
    idle_config(cx, pane).await;
    pane.read_with(cx, |pane, _| pane.error_message.clone())
        .expect("read the settings screen")
}

async fn changing_other_mcp_servers(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
) {
    let without = |entries: Value, name: &str| {
        json!(
            entries
                .as_array()
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|entry| entry["name"] != name)
                .collect::<Vec<_>>()
        )
    };
    let fill = |pane: &mut AgentConfigPane, name: &str| {
        pane.mcp_name = typed(name);
        pane.mcp_target = typed("added-command");
    };
    let before = desk.mcp_entries("proj-other");
    pane.update(cx, |pane, cx| {
        pane.choose_mcp_place("codex", "user", cx);
        fill(pane, "added");
        pane.save_mcp_server(cx);
    })
    .expect("add an MCP server");
    let failed = mcp_error(cx, pane).await;
    desk.judge("adding an MCP server", &json!(null), &json!(failed));
    let added = desk.mcp_entries("proj-other");
    desk.judge(
        "the chosen provider of an added MCP server",
        &json!("codex"),
        &mcp_entry(&added, "added")["provider"],
    );
    desk.judge(
        "every other MCP server after adding one",
        &before,
        &without(added.clone(), "added"),
    );

    pane.update(cx, |pane, cx| {
        pane.choose_mcp_place("codex", "user", cx);
        fill(pane, "docs");
        pane.save_mcp_server(cx);
    })
    .expect("add a server whose name is taken");
    let refused = mcp_error(cx, pane).await.is_some();
    desk.expect("the reason for a taken MCP name", refused);
    desk.judge(
        "an MCP server with the same name",
        &added,
        &desk.mcp_entries("proj-other"),
    );

    let files = |pane: &AgentConfigPane| {
        pane.mcp_servers
            .iter()
            .find(|item| item.name == "files")
            .cloned()
            .expect("the edited MCP server is listed")
    };
    desk.relay.refuse("GET", "/api/agent-config/mcp");
    pane.update(cx, |pane, cx| {
        let item = files(pane);
        pane.edit_mcp_server(&item, cx);
        pane.mcp_target = typed("my-command");
        pane.save_mcp_server(cx);
    })
    .expect("save while the servers cannot be read");
    let refused = mcp_error(cx, pane).await.is_some();
    desk.relay.allow_all();
    desk.expect("the reason for unread MCP servers", refused);
    desk.judge(
        "MCP servers that could not be read",
        &added,
        &desk.mcp_entries("proj-other"),
    );

    let mut theirs = mcp_entry(&added, "files")["spec"].clone();
    theirs["command"] = json!("their-command");
    theirs["env"]["TOKEN"] = json!("changed elsewhere");
    desk.server.ok(
        "PUT",
        "/api/agent-config/mcp",
        Some(&json!({"provider": "claude", "scope": "user", "name": "files", "spec": theirs})),
    );
    pane.update(cx, |pane, cx| pane.save_mcp_server(cx))
        .expect("save over a change made elsewhere");
    let clash = mcp_error(cx, pane).await.unwrap_or_default();
    desk.expect(
        "the name of the MCP value changed elsewhere",
        clash.contains("실행 명령어"),
    );
    desk.judge(
        "an MCP command changed elsewhere",
        &theirs,
        &mcp_entry(&desk.mcp_entries("proj-other"), "files")["spec"].clone(),
    );
    pane.update(cx, |pane, cx| pane.save_mcp_server(cx))
        .expect("save again");
    let failed = mcp_error(cx, pane).await;
    desk.judge("saving the MCP server again", &json!(null), &json!(failed));
    theirs["command"] = json!("my-command");
    let last = desk.mcp_entries("proj-other");
    desk.judge(
        "the rest of an MCP server changed elsewhere",
        &theirs,
        &mcp_entry(&last, "files")["spec"].clone(),
    );

    pane.update(cx, |pane, cx| {
        let item = files(pane);
        pane.delete_mcp_server(item, cx);
    })
    .expect("delete one MCP server");
    let failed = mcp_error(cx, pane).await;
    desk.judge("deleting one MCP server", &json!(null), &json!(failed));
    desk.judge(
        "every other MCP server after deleting one",
        &without(last, "files"),
        &desk.mcp_entries("proj-other"),
    );
}

async fn keeping_shared_mcp_servers(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
) {
    let spec = |command: &str| {
        json!({
            "type": "stdio", "command": command, "args": ["--kept"], "env": {"TOKEN": "kept"}
        })
    };
    let unknown = json!({
        "provider": "a-new-provider", "scope": "user", "name": "not-known", "spec": spec("kept")
    });
    desk.server.ok(
        "PUT",
        "/api/agent-config/mcp",
        Some(&json!({
            "servers": {
                "edited": spec("old-command"), "deleted": spec("gone"), "other": spec("stays")
            },
            "entries": [unknown],
        })),
    );
    let before = PROVIDERS.map(|provider| (provider.to_string(), desk.mcp_used_by(provider)));
    for (provider, used) in &before {
        assert!(
            ["edited", "deleted", "other"]
                .iter()
                .all(|name| used.contains_key(*name)),
            "{provider} does not use the shared MCP servers: {used:?}"
        );
    }
    let listed = |pane: &AgentConfigPane, name: &str| {
        pane.mcp_servers
            .iter()
            .find(|item| item.name == name)
            .cloned()
            .expect("the MCP server is listed")
    };
    pane.update(cx, |pane, cx| pane.reload_all(cx))
        .expect("load the shared MCP servers");
    idle_config(cx, pane).await;

    let mut expected = BTreeMap::from(before);
    for step in ["editing", "adding", "deleting"] {
        let changed = pane
            .update(cx, |pane, cx| match step {
                "editing" => {
                    let item = listed(pane, "edited");
                    pane.edit_mcp_server(&item, cx);
                    pane.mcp_target = typed("new-command");
                    pane.save_mcp_server(cx);
                    item.provider
                }
                "adding" => {
                    pane.choose_mcp_place("codex", "user", cx);
                    pane.mcp_name = typed("added");
                    pane.mcp_target = typed("added-command");
                    pane.save_mcp_server(cx);
                    "codex".to_string()
                }
                _ => {
                    let item = listed(pane, "deleted");
                    pane.delete_mcp_server(item.clone(), cx);
                    item.provider
                }
            })
            .expect("change one MCP server");
        let failed = mcp_error(cx, pane).await;
        desk.judge(
            &format!("{step} beside shared MCP servers"),
            &json!(null),
            &json!(failed),
        );
        let used = expected
            .get_mut(&changed)
            .expect("the changed row belongs to a provider that uses the shared MCP servers");
        match step {
            "editing" => {
                used.get_mut("edited").expect("the edited MCP server")["command"] =
                    json!("new-command")
            }
            "adding" => {}
            _ => drop(used.remove("deleted")),
        }
        for (provider, used) in &expected {
            let now = desk.mcp_used_by(provider);
            for name in ["other", "edited", "deleted"] {
                desk.judge(
                    &format!("shared MCP server {name} in {provider} after {step}"),
                    &json!(used.get(name)),
                    &json!(now.get(name)),
                );
            }
            desk.judge(
                &format!("the added MCP server in {provider} after {step}"),
                &json!(step != "editing" && provider == "codex"),
                &json!(now.contains_key("added")),
            );
        }
        let shown = pane
            .read_with(cx, |pane, _| {
                pane.mcp_servers
                    .iter()
                    .map(|item| json!([item.name, item.provider, item.command]))
                    .collect::<Vec<_>>()
            })
            .expect("read the settings screen");
        let saved = desk
            .mcp_entries(PROJECT)
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|entry| json!([entry["name"], entry["provider"], entry["spec"]["command"]]))
            .collect::<Vec<_>>();
        desk.judge(
            &format!("the MCP list on the screen after {step}"),
            &json!(saved),
            &json!(shown),
        );
        for (name, split) in [
            ("other", false),
            ("edited", true),
            ("deleted", step == "deleting"),
        ] {
            let users = expected
                .values()
                .filter(|used| used.contains_key(name))
                .count();
            let rows = shown
                .iter()
                .filter(|row| {
                    row[0] == name
                        && row[1]
                            .as_str()
                            .is_some_and(|provider| expected.contains_key(provider))
                })
                .count();
            desk.judge(
                &format!("rows of shared MCP server {name} after {step}"),
                &json!(if split { users } else { 1 }),
                &json!(rows),
            );
        }
    }

    for deleting in [false, true] {
        pane.update(cx, |pane, cx| {
            let item = listed(pane, "not-known");
            if deleting {
                pane.delete_mcp_server(item, cx);
            } else {
                pane.edit_mcp_server(&item, cx);
                pane.mcp_target = typed("changed");
                pane.save_mcp_server(cx);
            }
        })
        .expect("change a server of an unknown provider");
        let told = mcp_error(cx, pane).await.unwrap_or_default();
        desk.expect(
            "the reason for a provider the server does not know",
            told.contains("a-new-provider") && !told.contains("Unsupported"),
        );
    }
    desk.judge(
        "an MCP server of an unknown provider",
        &unknown["spec"],
        &mcp_entry(&desk.mcp_entries(PROJECT), "not-known")["spec"].clone(),
    );
}

async fn open_file(cx: &mut AsyncApp, pane: &Entity<AgentConfigPane>, file: &(String, String)) {
    pane.update(cx, |pane, cx| {
        pane.choose_file(file.0.clone(), file.1.clone(), cx);
    })
    .expect("press a file");
    until(cx, "the settings file", |cx| {
        pane.read_with(cx, |pane, _| {
            pane.loaded_file
                .as_ref()
                .is_some_and(|open| open.root == file.0 && open.path == file.1)
        })
        .expect("read the settings screen")
    })
    .await;
}

async fn leaving_an_unsaved_file(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
) {
    let written = "저장하지 않은 글";
    let shared = ("agentflow".to_string(), "INSTRUCTIONS.md".to_string());
    let shared_url = "/api/agent-config/file?root=agentflow&path=INSTRUCTIONS.md";
    let draft = |cx: &mut AsyncApp| {
        pane.read_with(cx, |pane, _| pane.file_draft.text().to_string())
            .expect("read the draft")
    };
    open_file(cx, pane, &shared).await;
    let other = pane
        .read_with(cx, |pane, _| {
            pane.files
                .iter()
                .find(|file| file.path != "INSTRUCTIONS.md")
                .map(|file| (file.root.clone(), file.path.clone()))
        })
        .expect("read the file list")
        .expect("another file is listed");
    let stored = desk.server.ok("GET", shared_url, None);
    pane.update(cx, |pane, _| pane.file_draft = typed(written))
        .expect("write in the shared instructions");
    open_file(cx, pane, &other).await;
    let own_text = draft(cx) != written;
    desk.expect("the text of the other settings file", own_text);
    open_file(cx, pane, &shared).await;
    desk.judge(
        "text written in a settings file",
        &json!(written),
        &json!(draft(cx)),
    );
    let after = desk.server.ok("GET", shared_url, None);
    desk.judge("a settings file that was only left", &stored, &after);
    pane.update(cx, |pane, cx| pane.save_current_file(cx))
        .expect("save the shared instructions");
    idle_config(cx, pane).await;
    let after = desk.server.ok("GET", shared_url, None);
    desk.judge(
        "saving the text written in a settings file",
        &json!(written),
        &after["content"],
    );

    open_file(cx, pane, &other).await;
    desk.relay.refuse("GET", "/api/agent-config/file");
    pane.update(cx, |pane, cx| {
        pane.choose_file(shared.0.clone(), shared.1.clone(), cx);
    })
    .expect("press a file that cannot be read");
    until(cx, "the read error", |cx| {
        pane.read_with(cx, |pane, _| pane.error_message.is_some())
            .expect("read the settings screen")
    })
    .await;
    desk.relay.allow_all();
    pane.update(cx, |pane, cx| {
        pane.file_draft = typed("읽지 못한 파일에 쓴 글");
        pane.save_current_file(cx);
    })
    .expect("save a file that was not read");
    idle_config(cx, pane).await;
    desk.judge(
        "a settings file that could not be read",
        &json!(written),
        &desk.server.ok("GET", shared_url, None)["content"],
    );

    let long = "가".repeat(100 * 1024);
    let seen = desk.server.ok("GET", shared_url, None);
    desk.server.ok(
        "PUT",
        "/api/agent-config/file",
        Some(&json!({
            "root": shared.0, "path": shared.1, "content": long, "expectedSha256": seen["sha256"]
        })),
    );
    pane.update(cx, |pane, _| pane.file_draft = ComposerBuffer::new())
        .expect("throw away the text that was not saved");
    open_file(cx, pane, &other).await;
    open_file(cx, pane, &shared).await;
    pane.update(cx, |pane, cx| {
        pane.error_message = None;
        pane.save_current_file(cx);
    })
    .expect("save a settings file that does not fit");
    let refused = mcp_error(cx, pane).await.is_some();
    let same = desk.server.ok("GET", shared_url, None)["content"] == json!(long);
    desk.expect("the end of a settings file that does not fit", same);
    desk.expect("the reason for a settings file that does not fit", refused);
}

async fn reading_and_saving_agy_settings(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
    home: &std::path::Path,
) {
    let agy_dir = home.join(".gemini/antigravity-cli");
    std::fs::create_dir_all(&agy_dir).expect("create fake agy dir");
    let blocked_marker = "fake-local-only";
    for name in [
        "oauth_creds.json",
        "antigravity-oauth-token",
        "history.jsonl",
    ] {
        std::fs::write(agy_dir.join(name), blocked_marker).expect("seed blocked fake file");
    }

    let agy_file = ("agy".to_string(), "settings.json".to_string());
    let agy_url = "/api/agent-config/file?root=agy&path=settings.json";
    let listed = desk.server.ok("GET", "/api/agent-config/files", None);
    let files = listed["files"].as_array().expect("agent-config files");
    desk.expect(
        "agy settings.json appears in the file list",
        files
            .iter()
            .any(|f| f["root"] == "agy" && f["path"] == "settings.json" && f["role"] == "settings"),
    );
    desk.expect(
        "agy blocked files stay out of the file list",
        files.iter().all(|f| {
            f["name"] != "oauth_creds.json"
                && f["name"] != "antigravity-oauth-token"
                && f["name"] != "history.jsonl"
        }),
    );

    let seed = "{\"toolPermission\":\"request-review\"}\n";
    desk.server.ok(
        "PUT",
        "/api/agent-config/file",
        Some(&json!({ "root": "agy", "path": "settings.json", "content": seed })),
    );
    open_file(cx, pane, &agy_file).await;
    let updated = "{\"toolPermission\":\"auto\"}\n";
    pane.update(cx, |pane, cx| {
        pane.file_draft = typed(updated);
        pane.save_current_file(cx);
    })
    .expect("save agy settings.json");
    idle_config(cx, pane).await;
    let saved = desk.server.ok("GET", agy_url, None);
    desk.judge(
        "saving agy settings.json",
        &json!(updated),
        &saved["content"],
    );

    for (method, path, body, allow_400) in [
        (
            "GET",
            "/api/agent-config/file?root=agy&path=oauth_creds.json",
            None,
            false,
        ),
        (
            "GET",
            "/api/files?root=agy&path=antigravity-oauth-token",
            None,
            false,
        ),
        (
            "GET",
            "/api/agent-config/file?root=agy&path=history.jsonl",
            None,
            false,
        ),
        (
            "PUT",
            "/api/files",
            Some(json!({ "root": "agy", "path": "oauth_creds.json", "content": "x" })),
            false,
        ),
        (
            "PUT",
            "/api/files",
            Some(json!({ "root": "agy", "path": "../escape.json", "content": "x" })),
            true,
        ),
    ] {
        let (status, _) = desk.server.ask(method, path, body.as_ref());
        let refused = status == 403 || (allow_400 && status == 400);
        desk.expect(&format!("refusing {method} {path}"), refused);
    }
    for name in [
        "oauth_creds.json",
        "antigravity-oauth-token",
        "history.jsonl",
    ] {
        let intact = std::fs::read_to_string(agy_dir.join(name)).expect("read fake file");
        desk.judge(
            &format!("unchanged {name}"),
            &json!(blocked_marker),
            &json!(intact),
        );
    }
}

async fn change_sub_agents(
    cx: &mut AsyncApp,
    desk: &Desk,
    pane: &Entity<BotsPane>,
    most_at_once: u8,
) -> bool {
    pane.update(cx, |pane, cx| {
        pane.mutate_bot_subagent_config(BOT, cx, |config, _| {
            config.max_concurrency = most_at_once;
        });
    })
    .expect("change the sub-agents");
    let (result, saved) = desk
        .answer(cx, "the sub-agents", |message| match message {
            BackendMsg::BotSettingsPatched {
                result,
                subagent_config,
                ..
            } => Some((result, subagent_config)),
            _ => None,
        })
        .await;
    let refused = result.is_err();
    pane.update(cx, |pane, cx| {
        pane.finish_bot_settings_patch(BOT, result, cx);
        if saved.is_some() {
            pane.set_bot_subagent_config(BOT, saved, cx);
        }
    })
    .expect("show the saved sub-agents");
    refused
}

async fn changing_sub_agents(cx: &mut AsyncApp, desk: &mut Desk) {
    let snapshot = desk
        .runtime
        .block_on(desk.client.get_snapshot())
        .expect("read the providers");
    let save = Arc::clone(&desk.backend);
    let pane = cx
        .new(|cx| {
            let mut pane = BotsPane::new(cx, test_callbacks());
            pane.set_registry(ProviderRegistry::from_snapshot(&snapshot), cx);
            pane.on_save_subagent_config = Some(Arc::new(move |bot_id, edit| {
                save.patch_bot_settings(bot_id, edit);
            }));
            pane
        })
        .expect("open the bot screen");
    let show = |cx: &mut AsyncApp, config: &Value| {
        let config = serde_json::from_value(config.clone()).expect("sub-agent config");
        pane.update(cx, |pane, cx| {
            pane.set_bot_subagent_config(BOT, Some(config), cx);
        })
        .expect("show the sub-agents");
    };

    desk.set_sub_agents(&json!({
        "mode": "auto", "maxConcurrency": 2, "failoverOnLimit": true,
        "subAgents": [
            {"harness": "agy", "model": "model-kept", "role": "그대로 둘 역할"},
            {"harness": "codex", "effort": "high"}
        ]
    }));
    let mut before = desk.sub_agents();
    show(cx, &before);
    change_sub_agents(cx, desk, &pane, 3).await;
    let after = desk.sub_agents();
    assert_eq!(after["maxConcurrency"], 3, "the new value is saved");
    before["maxConcurrency"] = json!(3);
    desk.judge("sub-agents hidden in automatic mode", &before, &after);

    let shown = desk.sub_agents();
    show(cx, &shown);
    let mut elsewhere = shown;
    elsewhere["failoverOnLimit"] = json!(false);
    desk.set_sub_agents(&elsewhere);
    change_sub_agents(cx, desk, &pane, 1).await;
    elsewhere["maxConcurrency"] = json!(1);
    let after = desk.sub_agents();
    desk.judge("sub-agents changed somewhere else", &elsewhere, &after);

    let shown_most = |cx: &mut AsyncApp| {
        pane.read_with(cx, |pane, _| {
            pane.bot_subagent_config(BOT)
                .map(|config| config.max_concurrency)
        })
        .expect("read the shown sub-agents")
    };
    elsewhere["maxConcurrency"] = json!(2);
    desk.set_sub_agents(&elsewhere);
    let refused = change_sub_agents(cx, desk, &pane, 3).await;
    desk.expect(
        "the reason for a sub-agent value changed elsewhere",
        refused,
    );
    let after = desk.sub_agents();
    desk.judge(
        "a sub-agent value changed somewhere else",
        &elsewhere,
        &after,
    );
    let shown = shown_most(cx);
    desk.expect("the latest sub-agents on the screen", shown == Some(2));
    desk.set_sub_agents(&elsewhere);
    show(cx, &elsewhere);

    desk.relay.refuse("GET", &format!("/api/bots/{BOT}"));
    let refused = change_sub_agents(cx, desk, &pane, 3).await;
    desk.relay.allow_all();
    desk.expect("the reason for unread sub-agents", refused);
    let after = desk.sub_agents();
    desk.judge("sub-agents that could not be read", &elsewhere, &after);
    let shown = shown_most(cx);
    desk.expect("the saved sub-agents on the screen", shown == Some(2));
}

async fn idle_vision(cx: &mut AsyncApp, pane: &Entity<FactoryIncidentsPane>) {
    until(cx, "the vision to settle", |cx| {
        pane.read_with(cx, |pane, _| !pane.loading && !pane.vision_saving)
            .expect("read the vision")
    })
    .await;
}

async fn save_vision(cx: &mut AsyncApp, pane: &Entity<FactoryIncidentsPane>) -> bool {
    pane.update(cx, |pane, cx| pane.save_vision(cx))
        .expect("save the vision");
    idle_vision(cx, pane).await;
    pane.read_with(cx, |pane, _| pane.error_message.is_some())
        .expect("read the vision")
}

async fn write_vision(cx: &mut AsyncApp, pane: &Entity<FactoryIncidentsPane>, text: &str) -> bool {
    pane.update(cx, |pane, _| pane.vision_editor.reset(text))
        .expect("write the vision");
    save_vision(cx, pane).await
}

async fn saving_the_vision(cx: &mut AsyncApp, desk: &mut Desk) {
    let saved = "# 목표\n먼저 적어 둔 글";
    let elsewhere = "# 목표\n다른 곳에서 고친 글";
    desk.set_vision(saved);
    desk.relay
        .refuse("GET", &format!("/api/projects/{PROJECT}/vision"));
    let (runtime, client) = (Arc::clone(&desk.runtime), desk.client.clone());
    let pane = cx
        .new(|cx| {
            let stop = cx.new(|_| FactoryStopControl::new(|_| true));
            let mut pane = FactoryIncidentsPane::new(cx, runtime, stop);
            pane.set_context(Some(client), Some(PROJECT.to_string()), None, None, cx);
            pane
        })
        .expect("open the vision");
    idle_vision(cx, &pane).await;
    let unread = "# 목표\n읽지 못한 채 쓴 글";
    let shown = |cx: &mut AsyncApp| {
        pane.read_with(cx, |pane, _| pane.vision_text().to_string())
            .expect("read the shown vision")
    };
    let refused = write_vision(cx, &pane, unread).await;
    desk.relay.allow_all();
    let after = desk.vision();
    desk.judge("vision text that was never read", &json!(saved), &after);
    desk.expect("the reason for an unread vision", refused);
    let refused = save_vision(cx, &pane).await;
    desk.expect("the reason for a vision read late", refused);
    let after = desk.vision();
    desk.judge("vision text that was read late", &json!(saved), &after);
    let typed_text = shown(cx) == unread;
    desk.expect("the typed vision after a late read", typed_text);
    let failed = save_vision(cx, &pane).await;
    let after = desk.vision();
    desk.expect("saving the vision again", !failed && after == json!(unread));

    desk.set_vision(saved);
    pane.update(cx, |pane, cx| pane.refresh(cx))
        .expect("read the vision again");
    idle_vision(cx, &pane).await;
    let refreshed = shown(cx) == saved;
    desk.expect("the saved vision after a refresh", refreshed);
    desk.set_vision(elsewhere);
    desk.set_vision(saved);
    let same_text = "# 목표\n같은 글 위에 쓴 글";
    let refused = write_vision(cx, &pane, same_text).await;
    let after = desk.vision();
    desk.expect(
        "saving over the same vision with a new revision",
        !refused && after == json!(same_text),
    );
    let during = "# 목표\n저장하는 동안 새로고침한 글";
    pane.update(cx, |pane, cx| {
        pane.vision_editor.reset(during);
        pane.save_vision(cx);
        pane.refresh(cx);
    })
    .expect("refresh while the vision is being saved");
    idle_vision(cx, &pane).await;
    let kept = shown(cx) == during;
    let after = desk.vision();
    desk.expect(
        "the typed vision after a refresh during a save",
        kept && after == json!(during),
    );
    desk.set_vision(elsewhere);
    let mine = "# 목표\n이 화면에서 고친 글";
    let refused = write_vision(cx, &pane, mine).await;
    let after = desk.vision();
    desk.judge(
        "vision text changed somewhere else",
        &json!(elsewhere),
        &after,
    );
    desk.expect("the reason for a vision changed elsewhere", refused);
    pane.update(cx, |pane, cx| pane.reload(cx))
        .expect("another action reads the project again");
    idle_vision(cx, &pane).await;
    let typed_text = shown(cx) == mine;
    desk.expect("the typed vision after another action", typed_text);
    let failed = save_vision(cx, &pane).await;
    let after = desk.vision();
    desk.expect(
        "saving over a changed vision",
        !failed && after == json!(mine),
    );

    let long = "가".repeat(100 * 1024);
    desk.set_vision(&long);
    pane.update(cx, |pane, cx| pane.refresh(cx))
        .expect("read the long vision");
    idle_vision(cx, &pane).await;
    let refused = save_vision(cx, &pane).await;
    let same = desk.vision() == json!(long);
    desk.judge(
        "the end of a vision that does not fit",
        &json!(true),
        &json!(same),
    );
    desk.expect("the reason for a vision that does not fit", refused);

    desk.set_vision("");
    let empty_first = "# 목표\n빈 비전 첫 저장";
    let (runtime, client) = (Arc::clone(&desk.runtime), desk.client.clone());
    let empty_pane = cx
        .new(|cx| {
            let stop = cx.new(|_| FactoryStopControl::new(|_| true));
            let mut pane = FactoryIncidentsPane::new(cx, runtime, stop);
            pane.set_context(Some(client), Some(PROJECT.to_string()), None, None, cx);
            pane
        })
        .expect("open the empty vision");
    idle_vision(cx, &empty_pane).await;
    let failed = write_vision(cx, &empty_pane, empty_first).await;
    let after = desk.vision();
    desk.expect(
        "saving an empty vision on the first click",
        !failed && after == json!(empty_first),
    );
}

async fn showing_the_rest_beside_unknown_inbox_values(cx: &mut AsyncApp, desk: &Desk) {
    let mut served = desk.server.ok("GET", "/api/snapshot", None);
    let known = |id: &str, title: &str| {
        json!({
            "id": id, "kind": "message", "status": "open", "notify": "needs_you", "title": title
        })
    };
    let unknown = |id: &str, title: &str| {
        json!({
            "id": id, "kind": "never_seen_kind", "status": "open",
            "notify": "never_seen_notify", "priority": "never_seen_priority", "title": title
        })
    };
    served["inbox"] = json!([
        known("known-first", "아는 알림"),
        unknown("unknown-served", "처음 보는 종류"),
        known("known-last", "뒤에 오는 알림"),
    ]);
    let mut snapshot: Snapshot = serde_json::from_value(served)
        .expect("a snapshot with inbox values this app does not know");
    let live = RawEventEnvelope {
        seq: snapshot.seq + 1,
        session_id: None,
        event_type: "inbox.created".to_string(),
        payload: json!({ "item": unknown("unknown-live", "실시간으로 온 처음 보는 종류") }),
        ts: String::new(),
    };
    assert_eq!(
        apply_domain_event(&mut snapshot, &live),
        AppliedEvent::Applied
    );
    let state = DeskState {
        inbox: snapshot.inbox.clone(),
        snapshot: Some(snapshot),
        last_seq: live.seq,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    };

    let (to_app, from_backend) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&desk.runtime), to_app));
    let generation = backend.connection_generation();
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    let hidden = WindowOptions {
        show: false,
        focus: false,
        ..Default::default()
    };
    let window = cx
        .open_window(hidden, move |window, cx| {
            cx.new(|cx| {
                DeskApp::new(
                    window,
                    cx,
                    &args,
                    backend,
                    bench,
                    from_backend,
                    None,
                    ConnectionMode::Local {
                        is_standalone: false,
                        identity: None,
                    },
                    None,
                    None,
                )
            })
        })
        .expect("open a window");
    window
        .update(cx, |app, _, cx| {
            let session = Arc::new(Mutex::new(None));
            app.handle_backend_msg(
                BackendMsg::ConnectionSnapshotUpdated(generation, Box::new(state)),
                &session,
                cx,
            );
            let mut shown: Vec<String> = app
                .inbox_pane
                .read(cx)
                .filtered_items()
                .into_iter()
                .map(|item| item.id)
                .collect();
            shown.sort();
            assert_eq!(
                shown,
                [
                    "known-first",
                    "known-last",
                    "unknown-live",
                    "unknown-served"
                ]
            );
            assert!(app.projects.iter().any(|project| project.id == PROJECT));
            for provider in PROVIDERS {
                let conversation = conversation_with(provider);
                assert!(
                    app.sessions_meta.contains_key(&conversation),
                    "{conversation} disappeared"
                );
            }
        })
        .expect("read the app");
}

async fn switching_server_clears_mcp_secrets_and_blocks_stale_save(
    cx: &mut AsyncApp,
    desk: &mut Desk,
    pane: &Entity<AgentConfigPane>,
) {
    let secret_item = AgentConfigMcpResponse {
        servers: json!([{
            "provider": "claude",
            "scope": "user",
            "name": "secret-server",
            "spec": {
                "type": "http",
                "url": "https://secret.example",
                "headers": {"Authorization": "Bearer super-secret"},
                "env": {"API_KEY": "do-not-leak"}
            }
        }]),
    }
    .normalized_servers()
    .remove(0);
    pane.update(cx, |view, cx| {
        view.mcp_servers = vec![secret_item.clone()];
        view.reload_all(cx);
    })
    .expect("reload before editing secret mcp");
    idle_config(cx, pane).await;
    pane.update(cx, |view, cx| {
        view.edit_mcp_server(&secret_item, cx);
        assert!(view.mcp_form_open);
        assert_eq!(view.mcp_target.text(), "https://secret.example");

        view.reset_connection(cx);
        assert!(!view.mcp_form_open);
        assert!(view.mcp_servers.is_empty());
        assert!(view.mcp_target.text().is_empty());
        assert!(!view.busy);
        assert!(!view.loading);

        view.save_mcp_server(cx);
        assert!(!view.busy);
    })
    .expect("verify reset_connection clears mcp secrets and blocks stale save");
    desk.expect("mcp secrets cleared on server switch", true);
}

pub fn run() {
    let server = RealServer::start();
    let home = server.home_dir();
    let folder = server.folder("project");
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
    direct.ok(
        "POST",
        "/api/projects",
        Some(&json!({"id": PROJECT, "name": PROJECT, "path": folder})),
    );
    if let Some(server) = server.lock().expect("server").as_ref() {
        for provider in PROVIDERS {
            server.add_conversation(&conversation_with(provider), PROJECT, provider);
        }
    }
    let runtime = Arc::new(Runtime::new().expect("tokio runtime"));
    let client = DeskClient::new(DeskConfig::new(&relay.url, TOKEN).expect("client config"))
        .expect("connect the client");
    let snapshot = runtime
        .block_on(client.get_snapshot())
        .expect("read the providers");
    let config_registry = ProviderRegistry::from_snapshot(&snapshot);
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
            pane.set_registry(config_registry);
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
            changing_sub_agents(cx, &mut desk).await;
            saving_the_vision(cx, &mut desk).await;
            idle_config(cx, &config).await;
            saving_an_mcp_server(cx, &mut desk, &config).await;
            changing_other_mcp_servers(cx, &mut desk, &config).await;
            keeping_shared_mcp_servers(cx, &mut desk, &config).await;
            leaving_an_unsaved_file(cx, &mut desk, &config).await;
            reading_and_saving_agy_settings(cx, &mut desk, &config, &home).await;
            switching_server_clears_mcp_secrets_and_blocks_stale_save(cx, &mut desk, &config).await;
            showing_the_rest_beside_unknown_inbox_values(cx, &desk).await;
            assert!(desk.lost.is_empty(), "values were lost: {:#?}", desk.lost);
            println!("keep_saved_values_real_server_journey: PASSED");
            drop(server.lock().expect("server").take());
            std::process::exit(0);
        })
        .detach();
    });
}
