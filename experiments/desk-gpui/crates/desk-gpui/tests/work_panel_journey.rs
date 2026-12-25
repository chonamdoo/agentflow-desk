use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::orchestration::{SwarmBatchDecisionAction, SwarmBatchState};
use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::diff_pane::InspectorTab;
use crate::icons::DeskAssets;
use crate::scenarios::session_question_answer_real_server_journey::{
    HOST_TOKEN, Journey, draw_window, http_json, make_temp_dir, seed_settings,
    start_isolated_server, wait_for,
};
use crate::theme::work_panel_layout::SIDE_PANEL_MIN_WINDOW;
use crate::thread_pane::can_interrupt_session;
use crate::thread_pane::slash_commands::SPLIT_NEEDS_TASK_KO;
use crate::work_archive::{ArchiveAction, ArchiveCard, ArchiveStep, UnfinishedWork};
use crate::work_board::WorkState;
use crate::work_panel::WorkPanelEvent;
use crate::work_request::{WorkAnswer, WorkRequestBody};
use crate::work_request_card::WorkRequestAction;
use crate::{CenterMode, DeskApp, build_app_keybindings, platform_titlebar_options};

#[path = "support/work_panel_todos.rs"]
mod todos;

const WAIT: Duration = Duration::from_secs(45);
const WINDOW_HEIGHT: f32 = 900.0;
const MODEL: &str = "claude-sonnet-4-6";
const POSTER: &str = "모집 포스터 시안 2장";
const COPY: &str = "모집 문구";
const POST: &str = "모집 글 올리기";
const GUIDE: &str = "여름 안내 글";
const PHOTO: &str = "여름 안내 사진";
const LEAVES: &str = "가을 안내 글";
const MAP: &str = "가을 안내 지도";
const APP_SWARM: &str = "PM에게 일을 나눈 계획을 부탁해요. 승인하면 시작해요";
const PROVIDER_SWARM: &str = "프로바이더가 가진 나누기";

const FAKE_CLAUDE: &str = r##"#!__PY__
import json, os, sys, time, urllib.request
log = "__LOG__"
argv = sys.argv[1:]

def emit(obj):
    print(json.dumps(obj), flush=True)

if argv == ["--version"]:
    print("2.1.353 (Claude Code)", flush=True)
    sys.exit(0)
if argv[:2] == ["auth", "status"]:
    emit({"loggedIn": True, "authMethod": "claude.ai", "apiProvider": "firstParty", "apiKeySource": "none", "subscriptionType": "max"})
    sys.exit(0)
if "-p" not in argv:
    if "initialize" in sys.stdin.readline():
        emit({"type": "control_response", "response": {"subtype": "success", "request_id": "req_1", "response": {"models": [{"value": "__MODEL__", "displayName": "Sonnet 4.6", "supportedEffortLevels": ["low", "medium", "high"]}]}}})
    sys.exit(0)
servers = {}
for i, arg in enumerate(argv):
    if arg == "--mcp-config" and i + 1 < len(argv):
        servers.update(json.load(open(argv[i + 1])).get("mcpServers", {}))
prompt = argv[argv.index("-p") + 1]
said = prompt.rsplit("\n[User Message]\n", 1)[-1]
opener = urllib.request.build_opener(urllib.request.ProxyHandler({}))

def call(step):
    server = servers.get(step["server"])
    if server is None:
        return {"missing_server": step["server"]}
    body = json.dumps({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": step["tool"], "arguments": step["arguments"]}}).encode()
    headers = dict(server.get("headers", {}))
    headers["Content-Type"] = "application/json"
    try:
        return json.loads(opener.open(urllib.request.Request(server["url"], data=body, method="POST", headers=headers), timeout=20).read().decode())
    except Exception as exc:
        return {"transport_error": str(exc)}

rule = {}
for name in sorted(os.listdir(os.path.join(log, "rules"))):
    path = os.path.join(log, "rules", name)
    if not name.endswith(".json"):
        continue
    candidate = json.load(open(path))
    if candidate["when"] in said:
        os.rename(path, path + ".used")
        rule = candidate
        break

sid = "claude-%d" % os.getpid()
record = os.path.join(log, "turn-%020d-%d.json" % (time.time_ns(), os.getpid()))
results = []

def save():
    part = record + ".part"
    json.dump({"when": rule.get("when"), "said": said, "results": results}, open(part, "w"))
    os.replace(part, record)

save()
emit({"type": "system", "subtype": "init", "session_id": sid})
for step in rule.get("steps", []):
    if "todos" in step:
        emit({"type": "assistant", "message": {"id": "todo-" + sid, "content": [{"type": "tool_use", "id": "tu-" + sid, "name": "TodoWrite", "input": {"todos": step["todos"]}}]}})
        emit({"type": "user", "message": {"content": [{"type": "tool_result", "tool_use_id": "tu-" + sid, "is_error": False, "content": "Todos updated"}]}})
    if "hold" in step:
        open(os.path.join(log, "ready-" + step["hold"]), "w").write("1")
        deadline = time.time() + 60
        while not os.path.exists(os.path.join(log, "go-" + step["hold"])) and time.time() < deadline:
            time.sleep(0.03)
    if "tool" in step:
        results.append(call(step))
        save()
text = rule.get("say", "네, 알겠어요.")
emit({"type": "assistant", "message": {"id": "m-" + sid, "content": [{"type": "text", "text": text}]}})
emit({"type": "result", "subtype": "success", "session_id": sid, "result": text})
"##;

const FAKE_AF: &str = r#"#!/bin/sh
case "${1:-}" in
  host) printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d' ;;
  state-root) exit 1 ;;
  status)
    if [ "${2:-}" = "--all" ] && [ -f "__ROOT__/board.json" ]; then cat "__ROOT__/board.json"; else
      printf '%s\n' '{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}'
    fi
    ;;
esac
"#;

fn write_program(path: &Path, body: &str) {
    std::fs::create_dir_all(path.parent().expect("program folder")).expect("mkdir program folder");
    std::fs::write(path, body).expect("write program");
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).expect("chmod program");
}

fn output_of(program: &str, dir: &Path, args: &[&str]) -> String {
    let out = Command::new(program)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("run program");
    assert!(
        out.status.success(),
        "{program} {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Provider {
    root: PathBuf,
}

impl Provider {
    fn install(root: &Path) -> Self {
        let logs = root.join("logs");
        std::fs::create_dir_all(logs.join("rules")).expect("mkdir rules");
        let python = output_of(
            "python3",
            root,
            &["-c", "import sys; print(sys.executable)"],
        );
        write_program(
            &root.join("bin/claude"),
            &FAKE_CLAUDE
                .replace("__PY__", &python)
                .replace("__MODEL__", MODEL)
                .replace("__LOG__", &logs.display().to_string()),
        );
        let af = root.join("fake-af.sh");
        write_program(
            &af,
            &FAKE_AF.replace("__ROOT__", &root.display().to_string()),
        );
        std::fs::create_dir_all(root.join("data")).expect("mkdir data");
        std::fs::write(
            root.join("data/tools.lock.json"),
            json!({"schema": 1, "af": {"path": af.display().to_string()}}).to_string(),
        )
        .expect("write tools lock");
        Self {
            root: root.to_path_buf(),
        }
    }

    fn write(&self, name: &str, body: &Value) {
        let target = self.root.join(name);
        let part = target.with_extension("part");
        std::fs::write(&part, body.to_string()).expect("write part");
        std::fs::rename(&part, &target).expect("publish file");
    }

    fn rule(&self, order: &str, when: &str, steps: Value, say: &str) {
        self.write(
            &format!("logs/rules/{order}.json"),
            &json!({"when": when, "steps": steps, "say": say}),
        );
    }

    fn release(&self, hold: &str) {
        std::fs::write(self.root.join(format!("logs/go-{hold}")), "1").expect("release");
    }

    fn holds(&self, hold: &str) -> bool {
        self.root.join(format!("logs/ready-{hold}")).exists()
    }

    fn turns(&self) -> Vec<Value> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(self.root.join("logs"))
            .expect("read logs")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| {
                path.extension().is_some_and(|ext| ext == "json")
                    && path
                        .file_name()
                        .is_some_and(|name| name.to_string_lossy().starts_with("turn-"))
            })
            .collect();
        files.sort();
        files
            .iter()
            .map(|path| {
                serde_json::from_slice(&std::fs::read(path).expect("read turn")).expect("turn")
            })
            .collect()
    }

    fn turn(&self, when: &str) -> Option<Value> {
        self.turns().into_iter().find(|turn| turn["when"] == when)
    }
}

fn result_tool(arguments: Value) -> Value {
    json!({
        "server": "afdesk_work_items", "tool": "desk.session.work.submit_result",
        "arguments": arguments
    })
}

fn write_rules(provider: &Provider, head: &str) {
    let slice = |name: &str, title: &str, completion: &str, depends_on: &[&str]| {
        json!({
            "ref": name, "task": format!("{title} 작업을 해요"), "title": title,
            "provider": "claude", "model": MODEL, "kind": "design", "completion": completion,
            "dependsOn": depends_on
        })
    };
    provider.rule(
        "10-plan",
        "봄 모집 준비",
        json!([{
            "server": "afdesk_pm", "tool": "plan_slices",
            "arguments": {"baseOid": head, "slices": [
                slice("poster", POSTER, "human_choice", &[]),
                slice("copy", COPY, "human_approval", &[]),
                slice("post", POST, "human_approval", &["poster", "copy"])
            ]}
        }]),
        "세 가지로 나눴어요. 계획을 보고 승인해 주세요.",
    );
    let poster = |color: &str| {
        format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='320' height='200'><rect width='320' height='200' fill='{color}'/></svg>"
        )
    };
    provider.rule(
        "20-poster",
        &format!("# {POSTER}"),
        json!([
            {"todos": [
                {"content": "자료 읽기", "status": "completed", "activeForm": "자료 읽기"},
                {"content": "시안 그리기", "status": "in_progress", "activeForm": "시안 그리기"}
            ]},
            {"hold": "poster"},
            result_tool(json!({"title": "시안을 골라 주세요", "options": [
                {"title": "따뜻한 색", "format": "svg", "content": poster("#d97706")},
                {"title": "차가운 색", "format": "svg", "content": poster("#2563eb")}
            ]}))
        ]),
        "시안 두 장을 그렸어요.",
    );
    provider.rule(
        "30-copy",
        &format!("# {COPY}"),
        json!([
            {"hold": "copy"},
            result_tool(json!({"title": "문구를 확인해 주세요", "content": "**봄 모집**을 시작해요. 이번 주까지 신청해 주세요."}))
        ]),
        "문구를 썼어요.",
    );
    provider.rule(
        "40-copy-again",
        "더 짧게",
        json!([result_tool(
            json!({"title": "줄인 문구를 확인해 주세요", "content": "봄 모집, 이번 주까지"})
        )]),
        "더 짧게 고쳤어요.",
    );
    provider.rule(
        "50-post",
        &format!("# {POST}"),
        json!([{"hold": "post"}]),
        "글을 준비했어요.",
    );
    provider.rule(
        "60-again",
        "이어서",
        json!([
            {"hold": "again"},
            result_tool(json!({"title": "올릴 글을 확인해 주세요", "content": "봄 모집을 시작해요."}))
        ]),
        "이어서 했어요.",
    );
    provider.rule(
        "11-plan-guide",
        "여름 안내 준비",
        json!([{
            "server": "afdesk_pm", "tool": "plan_slices",
            "arguments": {"baseOid": head, "slices": [
                slice("guide", GUIDE, "human_approval", &[]),
                slice("photo", PHOTO, "human_approval", &[])
            ]}
        }]),
        "두 가지로 나눴어요. 계획을 보고 승인해 주세요.",
    );
    provider.rule(
        "12-plan-leaves",
        "가을 안내 준비",
        json!([{
            "server": "afdesk_pm", "tool": "plan_slices",
            "arguments": {"baseOid": head, "slices": [
                slice("leaves", LEAVES, "human_approval", &[]),
                slice("map", MAP, "human_approval", &[])
            ]}
        }]),
        "두 가지로 나눴어요. 계획을 보고 승인해 주세요.",
    );
    provider.rule(
        "82-leaves",
        &format!("# {LEAVES}"),
        json!([{"hold": "leaves"}]),
        "가을 글을 썼어요.",
    );
    provider.rule(
        "83-map",
        &format!("# {MAP}"),
        json!([{"hold": "map"}]),
        "지도를 그렸어요.",
    );
    provider.rule(
        "80-guide",
        &format!("# {GUIDE}"),
        json!([{"hold": "guide"}]),
        "안내 글을 썼어요.",
    );
    provider.rule(
        "81-photo",
        &format!("# {PHOTO}"),
        json!([{"hold": "photo"}]),
        "안내 사진을 골랐어요.",
    );
    provider.rule(
        "70-status",
        "지금 어때",
        json!([]),
        "확인할 결과가 두 개 있어요.",
    );
    todos::write_rules(provider);
}

struct Server<'a> {
    base_url: &'a str,
}

impl Server<'_> {
    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, value) = http_json(self.base_url, method, path, HOST_TOKEN, body.as_ref());
        assert!((200..300).contains(&status), "{path}: {status} {value}");
        value
    }

    fn work_tasks(&self, pm: &str) -> (u16, Value) {
        let path = format!("/api/sessions/{pm}/work-tasks");
        http_json(self.base_url, "GET", &path, HOST_TOKEN, None)
    }

    fn task(&self, pm: &str, name: &str) -> Result<Value, String> {
        let (status, board) = self.work_tasks(pm);
        board["tasks"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|task| task["ref"] == name)
            .cloned()
            .ok_or_else(|| format!("no {name} in the list: {status} {board}"))
    }

    fn session(&self, id: &str) -> Value {
        self.ok("GET", &format!("/api/sessions/{id}"), None)["session"].clone()
    }

    fn project_of(&self, session: &str) -> String {
        self.session(session)["projectId"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    }

    fn lists(&self, project: &str) -> bool {
        self.ok("GET", "/api/projects", None)
            .as_array()
            .expect("the project list")
            .iter()
            .any(|row| row["id"] == project)
    }

    fn finished(&self, pm: &str, name: &str) -> bool {
        self.task(pm, name)
            .is_ok_and(|task| task["status"] == "done")
    }
}

struct World<'a> {
    server: Server<'a>,
    provider: &'a Provider,
    pm: String,
    plain: String,
    late: String,
    helper: String,
    quiet: String,
}

impl World<'_> {
    fn explain(&self, err: &str, conversation: &str) -> String {
        let (status, board) = self.server.work_tasks(conversation);
        let turns: Vec<Value> = self
            .provider
            .turns()
            .iter()
            .map(|turn| turn["when"].clone())
            .collect();
        format!("{err}; server: {status} {board}; turns: {turns:?}")
    }
}

fn create_world<'a>(base_url: &'a str, provider: &'a Provider) -> World<'a> {
    let server = Server { base_url };
    let models = server.ok(
        "POST",
        "/api/providers/claude/refresh-models",
        Some(json!({})),
    );
    assert!(models.to_string().contains(MODEL), "models: {models}");
    let workspace = provider.root.join("workspace");
    std::fs::create_dir_all(workspace.join("src")).expect("mkdir workspace");
    std::fs::write(workspace.join("src/a.rs"), "fn a() {}\n").expect("seed workspace");
    let commands = workspace.join(".claude/commands");
    std::fs::create_dir_all(&commands).expect("mkdir provider commands");
    std::fs::write(
        commands.join("swarm.md"),
        format!("---\ndescription: {PROVIDER_SWARM}\n---\n\n$ARGUMENTS\n"),
    )
    .expect("write the provider command");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "work-panel"],
        &["config", "user.email", "work-panel@example.com"],
        &["add", "-A"],
        &["commit", "-q", "-m", "seed"],
    ] {
        output_of("git", &workspace, args);
    }
    write_rules(
        provider,
        &output_of("git", &workspace, &["rev-parse", "HEAD"]),
    );
    let garden = provider.root.join("garden");
    output_of(
        "git",
        &provider.root,
        &["clone", "-q", "workspace", "garden"],
    );
    let register = |name: &str, folder: &Path| {
        let place = folder.display().to_string();
        let created = server.ok(
            "POST",
            "/api/projects",
            Some(json!({"name": name, "path": place})),
        );
        let id = created["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        let row = json!({
            "id": id, "path": place, "board": {"cards": [], "runs": [], "requests": []}
        });
        (id, row)
    };
    let (project, row) = register("work-panel", &workspace);
    let (garden, garden_row) = register("garden", &garden);
    provider.write(
        "board.json",
        &json!({"schema": "af-board/1", "global": {}, "projects": [row, garden_row]}),
    );
    for project in [&project, &garden] {
        server.ok(
            "POST",
            &format!("/api/orchestration/projects/{project}/pm"),
            Some(json!({"provider": "claude"})),
        );
    }
    let conversation = |project: &str, role: &str, title: &str| {
        let created = server.ok(
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": project, "provider": "claude", "model": MODEL,
                "autonomy": "supervised", "role": role, "title": title
            })),
        );
        let id = created["sessionId"]
            .as_str()
            .or_else(|| created["session"]["id"].as_str())
            .expect("session id")
            .to_string();
        server.ok(
            "POST",
            &format!("/api/sessions/{id}/messages"),
            Some(json!({"text": "안녕하세요"})),
        );
        id
    };
    let pm = conversation(&project, "pm", "봄 모집");
    let plain = conversation(&project, "pm", "나누지 않은 대화");
    let helper = conversation(&project, "agent", "PM이 아닌 대화");
    let quiet = conversation(&project, "pm", "열지 않은 대화");
    let late = conversation(&garden, "pm", "가을 준비");
    World {
        pm,
        plain,
        late,
        helper,
        quiet,
        server,
        provider,
    }
}

struct Stage<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: Entity<DeskApp>,
}

impl Stage<'_> {
    fn read<T>(&mut self, read: impl FnOnce(&DeskApp, &gpui::App) -> T) -> Result<T, String> {
        self.app
            .read_with(self.cx, read)
            .map_err(|err| err.to_string())
    }

    fn update<T>(
        &mut self,
        update: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>) -> T,
    ) -> Result<T, String> {
        self.app
            .update(self.cx, update)
            .map_err(|err| err.to_string())
    }

    async fn until(
        &mut self,
        label: &str,
        reached: impl Fn(&DeskApp, &gpui::App) -> bool,
    ) -> Result<(), String> {
        let app = self.app.clone();
        wait_for(self.cx, label, WAIT, |cx| {
            app.read_with(cx, &reached).map_err(|err| err.to_string())
        })
        .await
    }

    async fn resize(&mut self, width: f32) -> Result<(), String> {
        let target = size(px(width), px(WINDOW_HEIGHT));
        let window = self.window;
        window
            .update(self.cx, |_, window, _| window.resize(target))
            .map_err(|err| err.to_string())?;
        wait_for(self.cx, "window resize", WAIT, |cx| {
            window
                .update(cx, |_, window, _| window.viewport_size() == target)
                .map_err(|err| err.to_string())
        })
        .await?;
        draw_window(window, self.cx)
    }

    async fn open(&mut self, session: &str) -> Result<(), String> {
        let target = session.to_string();
        self.update(|app, cx| {
            app.center_mode = CenterMode::Project;
            app.select_session(target.clone(), cx);
        })?;
        self.until("selected session", |app, cx| {
            app.active_session_id.as_deref() == Some(session)
                && app.thread_pane.read(cx).session_id.as_deref() == Some(session)
        })
        .await
    }

    async fn send_draft(&mut self, draft: &str) -> Result<Option<String>, String> {
        let ready = self
            .until("composer ready", |app, cx| {
                app.thread_pane.read(cx).can_send()
            })
            .await;
        if let Err(err) = ready {
            let state = self.read(|app, cx| {
                let pane = app.thread_pane.read(cx);
                format!(
                    "connected={} controls={} error={:?}",
                    pane.send_connection().is_some(),
                    pane.controls_ready(),
                    pane.error_message
                )
            })?;
            return Err(format!("{err}: {state}"));
        }
        self.update(|app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.error_message = None;
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, draft);
                pane.trigger_send(cx);
                pane.error_message.clone()
            })
        })
    }

    fn swarm_commands(&mut self) -> Result<Vec<String>, String> {
        self.update(|app, cx| {
            app.thread_pane.update(cx, |pane, _| {
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, "/swarm");
                let listed = pane.active_slash_popup();
                pane.composer.clear();
                listed
                    .into_iter()
                    .flat_map(|(_, items, _)| items)
                    .map(|item| item.description)
                    .collect()
            })
        })
    }

    async fn lists_only(&mut self, wanted: &str) -> Result<(), String> {
        let started = Instant::now();
        loop {
            let listed = self.swarm_commands()?;
            if listed == [wanted] {
                return Ok(());
            }
            if started.elapsed() > WAIT {
                return Err(format!("/swarm must be {wanted:?} only: {listed:?}"));
            }
            self.cx
                .background_executor()
                .timer(Duration::from_millis(50))
                .await;
        }
    }

    async fn sends_as_typed(
        &mut self,
        world: &World<'_>,
        session: &str,
        draft: &str,
    ) -> Result<(), String> {
        let refused = self.send_draft(draft).await?;
        check(
            refused.is_none(),
            &format!("{draft} must be sent: {refused:?}"),
        )?;
        self.until_real("the provider got the typed command", || {
            world.provider.turns().iter().any(|turn| {
                turn["said"]
                    .as_str()
                    .is_some_and(|said| said.contains(draft))
            })
        })
        .await?;
        self.until_real("the finished answer", || {
            let status = world.server.session(session)["status"].to_string();
            !can_interrupt_session(status.trim_matches('"'))
        })
        .await?;
        self.until("the finished answer on screen", |app, cx| {
            !can_interrupt_session(&app.thread_pane.read(cx).session_status)
        })
        .await
    }

    async fn until_real(
        &mut self,
        label: &str,
        mut reached: impl FnMut() -> bool,
    ) -> Result<(), String> {
        wait_for(self.cx, label, WAIT, |_| Ok(reached())).await
    }

    #[cfg(feature = "gallery-observe")]
    fn observe(&mut self) -> Result<Vec<gpui::observe::ObservedNode>, String> {
        self.window
            .update(self.cx, |_, window, cx| {
                window.observe_begin();
                window.draw(cx).clear();
                window.observe_take()
            })
            .map_err(|err| err.to_string())
    }

    #[cfg(feature = "gallery-observe")]
    fn dispatch(&mut self, events: Vec<gpui::PlatformInput>) -> Result<(), String> {
        self.window
            .update(self.cx, |_, window, cx| {
                for event in events {
                    window.observe_dispatch_event(event, cx);
                }
            })
            .map_err(|err| err.to_string())
    }

    #[cfg(feature = "gallery-observe")]
    fn press(
        &mut self,
        id: &str,
        _: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>),
    ) -> Result<(), String> {
        use gpui::{
            Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
            ScrollDelta, ScrollWheelEvent, TouchPhase, point,
        };
        for _ in 0..12 {
            let nodes = self.observe()?;
            let node = nodes
                .iter()
                .find(|node| node.id.as_deref() == Some(id))
                .ok_or_else(|| {
                    let seen: Vec<&str> = nodes
                        .iter()
                        .filter_map(|node| node.id.as_deref())
                        .filter(|seen| seen.contains("work") || seen.contains("swarm"))
                        .collect();
                    format!("{id} is not on screen: {seen:?}")
                })?;
            let shown = node.bounds.intersect(&node.clip);
            if shown.size.height > px(6.0) && shown.size.width > px(6.0) {
                let position = shown.center();
                let modifiers = Modifiers::default();
                let button = MouseButton::Left;
                self.dispatch(vec![
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers,
                    }),
                    PlatformInput::MouseDown(MouseDownEvent {
                        button,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                ])?;
                println!("work_panel_journey: clicked {id}");
                return Ok(());
            }
            let down = node.bounds.top() >= node.clip.bottom();
            let position = node.clip.center();
            self.dispatch(vec![PlatformInput::ScrollWheel(ScrollWheelEvent {
                position,
                delta: ScrollDelta::Pixels(point(px(0.0), px(if down { -80.0 } else { 80.0 }))),
                modifiers: Modifiers::default(),
                touch_phase: TouchPhase::Moved,
            })])?;
        }
        Err(format!("{id} stays outside its scroll area"))
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn press(
        &mut self,
        _: &str,
        act: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>),
    ) -> Result<(), String> {
        self.update(act)?;
        draw_window(self.window, self.cx)
    }

    #[cfg(feature = "gallery-observe")]
    fn shows(&mut self, wanted: &[&str], hidden: &[&str]) -> Result<(), String> {
        let nodes = self.observe()?;
        let found = |wanted: &str| {
            nodes.iter().find_map(|node| {
                if wanted.is_ascii() {
                    return node.id.clone().filter(|id| id.starts_with(wanted));
                }
                let text = node.text.as_ref().map(|text| text.text.to_string());
                text.filter(|text| text.contains(wanted))
            })
        };
        for text in wanted {
            check(found(text).is_some(), &format!("{text} must be on screen"))?;
        }
        for text in hidden {
            let seen = found(text);
            check(
                seen.is_none(),
                &format!("{text} must not be on screen: {seen:?}"),
            )?;
        }
        Ok(())
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn shows(&mut self, _: &[&str], _: &[&str]) -> Result<(), String> {
        draw_window(self.window, self.cx)
    }

    #[cfg(feature = "gallery-observe")]
    fn type_words(&mut self, _: &str, words: &str) -> Result<(), String> {
        self.observe()?;
        self.window
            .update(self.cx, |_, window, cx| {
                for word in words.chars() {
                    let keystroke = gpui::Keystroke {
                        modifiers: gpui::Modifiers::default(),
                        key: word.to_string(),
                        key_char: Some(word.to_string()),
                    };
                    window.dispatch_keystroke(keystroke, cx);
                    window.draw(cx).clear();
                }
            })
            .map_err(|err| err.to_string())
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn type_words(&mut self, request: &str, words: &str) -> Result<(), String> {
        self.update(|app, cx| {
            app.act_on_work_request(request, WorkRequestAction::Type(words.to_string()), cx);
        })
    }

    #[cfg(feature = "gallery-observe")]
    fn capture(&mut self, name: &str) -> Result<(), String> {
        let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
            return Ok(());
        };
        self.observe()?;
        let (width, height, mut bytes) = self
            .window
            .update(self.cx, |_, window, _| window.observe_render_image())
            .map_err(|err| err.to_string())?
            .ok_or("no frame to capture")?;
        for pixel in bytes.chunks_exact_mut(4) {
            pixel.swap(0, 2);
        }
        std::fs::create_dir_all(&folder).map_err(|err| err.to_string())?;
        image::save_buffer(
            folder.join(format!("{name}.png")),
            &bytes,
            width,
            height,
            image::ColorType::Rgba8,
        )
        .map_err(|err| err.to_string())
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn capture(&mut self, _: &str) -> Result<(), String> {
        Ok(())
    }

    fn press_request(
        &mut self,
        action: &str,
        request: &str,
        act: WorkRequestAction,
    ) -> Result<(), String> {
        let id = format!("work-request-{action}-{request}");
        self.press(&id, |app, cx| app.act_on_work_request(request, act, cx))
    }

    fn press_row(&mut self, task_id: &str, session: &str) -> Result<(), String> {
        let panel = self.read(|app, cx| app.diff_pane.read(cx).work_panel.clone())?;
        let session = session.to_string();
        self.press(&format!("work-row-{task_id}"), move |_, cx| {
            panel.update(cx, |_, cx| cx.emit(WorkPanelEvent::OpenSession(session)));
        })
    }

    fn press_pm_row(&mut self) -> Result<(), String> {
        let panel = self.read(|app, cx| app.diff_pane.read(cx).work_panel.clone())?;
        self.press("work-row-pm", move |_, cx| {
            panel.update(cx, |panel, cx| panel.open_pm_conversation(cx));
        })
    }

    async fn ready_request(&mut self, title: &str) -> Result<String, String> {
        let find = |app: &DeskApp| {
            app.work_requests()
                .cards()
                .iter()
                .find(|card| card.title == title && matches!(card.body, WorkRequestBody::Ready(_)))
                .map(|card| card.request_id().to_string())
        };
        if let Err(err) = self.until(title, |app, _| find(app).is_some()).await {
            let cards = self.read(|app, _| {
                let cards = app.work_requests().cards().iter();
                cards
                    .map(|card| {
                        let ready = matches!(card.body, WorkRequestBody::Ready(_));
                        format!(
                            "{} ready={ready} writing={} typed={:?} sending={} error={:?}",
                            card.title, card.writing, card.typed, card.sending, card.error
                        )
                    })
                    .collect::<Vec<_>>()
            })?;
            let board = self.read(|app, _| {
                let tasks = app.work_board().map(|board| {
                    let tasks = board.tasks.iter();
                    let tasks: Vec<_> = tasks
                        .map(|task| (task.title.clone(), task.state, task.request.is_some()))
                        .collect();
                    (board.revision.clone(), tasks)
                });
                (tasks, app.active_session_id.clone(), app.center_mode)
            })?;
            return Err(format!("{err}: {cards:?}; board: {board:?}"));
        }
        Ok(self.read(|app, _| find(app))?.unwrap_or_default())
    }

    fn toggle_panel(&mut self) -> Result<(), String> {
        let app = self.app.clone();
        self.window
            .update(self.cx, |_, window, cx| {
                app.update(cx, |app, cx| app.toggle_diff_pane(window, cx));
            })
            .map_err(|err| err.to_string())
    }

    fn header_button_leads_to_the_changes_and_back(&mut self) -> Result<(), String> {
        self.toggle_panel()?;
        check(
            self.read(|app, cx| !app.folded_work_list_visible(cx))?,
            "the header button must fold the open list",
        )?;
        self.toggle_panel()?;
        check(
            self.read(|app, cx| app.right_panel_visible(cx) && !app.work_panel_folded(cx))?,
            "the header button must still open the changed files in a narrow window",
        )?;
        self.shows(&["inspector-tab-changes", "inspector-tab-work"], &[])?;
        self.press("inspector-tab-work", |app, cx| {
            app.diff_pane
                .update(cx, |pane, cx| pane.pick_tab(InspectorTab::Work, cx));
        })?;
        check(
            self.read(|app, cx| app.folded_work_list_visible(cx))?,
            "the work tab must open the list in the conversation",
        )
    }

    async fn viewing(&mut self, session: &str) -> Result<(), String> {
        self.until("the chosen conversation in the center", |app, _| {
            app.active_session_id.as_deref() == Some(session)
        })
        .await
    }
}

fn check(passed: bool, label: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| label.to_string())
}

async fn nothing_shows_while_the_server_flag_is_off(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage
        .until("sessions from the real server", |app, _| {
            app.sessions_meta.contains_key(&world.pm)
                && app.sessions_meta.contains_key(&world.plain)
                && app.sessions_meta.contains_key(&world.helper)
                && app.picker_catalog_loaded
                && app
                    .picker_providers
                    .iter()
                    .any(|provider| provider.id == "claude" && !provider.models.is_empty())
        })
        .await?;
    stage.open(&world.pm).await?;
    check(
        world.server.work_tasks(&world.pm).0 == 503,
        "the server must refuse the list while its flag is off",
    )?;
    check(
        stage.read(|app, cx| {
            !app.work_tasks_enabled()
                && app.diff_pane.read(cx).active_tab != InspectorTab::Work
                && !app.right_panel_visible(cx)
        })?,
        "the panel must stay hidden while the flag is off",
    )?;
    stage.shows(&[], &["inspector-tab-work", "work-brief-bar", "work-panel"])?;
    stage.lists_only(PROVIDER_SWARM).await?;
    stage
        .sends_as_typed(world, &world.pm, "/swarm 여름 모집 준비")
        .await
}

async fn the_flag_turns_the_feature_on(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    backend: &Arc<BackendController>,
) -> Result<(), String> {
    world.server.ok(
        "PATCH",
        "/api/settings",
        Some(json!({"sessions": {"pmWorkTasks": true}})),
    );
    let config =
        DeskConfig::new(world.server.base_url, HOST_TOKEN).map_err(|err| err.to_string())?;
    backend.connect_client(DeskClient::new(config).map_err(|err| err.to_string())?);
    stage
        .until("the feature after the owner turned it on", |app, _| {
            app.work_tasks_enabled()
        })
        .await?;
    stage.open(&world.plain).await?;
    draw_window(stage.window, stage.cx)?;
    check(
        stage.read(|app, cx| !app.right_panel_visible(cx))?,
        "an undivided conversation without changed files must not open the panel by itself",
    )?;
    stage.lists_only(APP_SWARM).await
}

async fn other_conversations_keep_the_provider_command(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.helper).await?;
    stage.lists_only(PROVIDER_SWARM).await?;
    stage
        .sends_as_typed(world, &world.helper, "/swarm 가을 모집 준비")
        .await?;
    let project = stage.read(|app, _| app.active_project_id.clone())?;
    check(project.is_some(), "the conversation belongs to a project")?;
    stage.update(|app, cx| app.begin_new_project_task(project, None, cx))?;
    stage.lists_only(APP_SWARM).await?;
    let slot = stage.read(|app, _| app.session_slot.clone())?;
    stage.update(|app, cx| app.navigate_home(&slot, cx))?;
    let listed = stage.swarm_commands()?;
    check(
        listed.iter().all(|shown| shown != APP_SWARM),
        &format!("home belongs to no project: {listed:?}"),
    )
}

fn proposed_plan(app: &DeskApp) -> Option<(String, String)> {
    app.swarm_batches_state
        .batches()
        .iter()
        .find(|batch| batch.state == SwarmBatchState::Proposed)
        .map(|batch| (batch.batch_id.clone(), batch.plan_sha.clone()))
}

fn approve_plan(stage: &mut Stage<'_>) -> Result<(), String> {
    let (batch, sha) = stage
        .read(|app, _| proposed_plan(app))?
        .ok_or("the plan disappeared")?;
    stage.press("swarm-batch-approve", move |app, _| {
        let guard = app.swarm_action_guard();
        let request = app
            .swarm_batches_state
            .begin_decision(&batch, &sha, SwarmBatchDecisionAction::Approve, guard)
            .expect("approve the plan");
        app.backend.decide_swarm_batch(
            request.project_id,
            request.batch_id,
            request.plan_sha,
            request.action,
            request.generation,
            request.compositions_shown,
        );
    })
}

async fn a_plan_is_asked_and_approved(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.pm).await?;
    check(
        stage.send_draft("/swarm").await?.as_deref() == Some(SPLIT_NEEDS_TASK_KO),
        "an empty command must ask what to split",
    )?;
    let refused = stage.send_draft("/swarm 봄 모집 준비").await?;
    check(refused.is_none(), &format!("the plan request: {refused:?}"))?;
    let waited = stage
        .until("the plan waiting for a person", |app, _| {
            proposed_plan(app).is_some()
        })
        .await;
    let asked = world.provider.turn("봄 모집 준비").unwrap_or_default();
    waited.map_err(|err| format!("{err}: {asked}"))?;
    let said = asked["said"].as_str().unwrap_or_default();
    check(
        said.contains("나눠서 계획을 내 주세요") && !said.contains("/swarm"),
        "the PM must get a plan request, not the raw command",
    )?;
    check(
        stage.read(|app, cx| !app.right_panel_visible(cx))?,
        "a plan nobody approved must not open the panel",
    )?;
    stage.shows(&["swarm-details-toggle"], &["swarm-details-copy-"])?;
    stage.capture("1-plan")?;
    #[cfg(feature = "gallery-observe")]
    {
        stage.press("swarm-details-toggle", |_, _| {})?;
        stage.shows(&["swarm-details-copy-", "계획 ID", "작업 ID"], &[])?;
        stage.capture("1-plan-details")?;
        stage.press("swarm-details-toggle", |_, _| {})?;
    }
    approve_plan(stage)?;
    stage
        .until("the panel opened by started work", |app, cx| {
            app.right_panel_visible(cx) && app.diff_pane.read(cx).active_tab == InspectorTab::Work
        })
        .await?;
    let provider = world.provider;
    let working = stage
        .until_real("two tasks at work", || {
            provider.holds("poster") && provider.holds("copy")
        })
        .await;
    working.map_err(|err| world.explain(&err, &world.pm))?;
    let last = world.server.task(&world.pm, "post")?;
    check(
        last["status"] == "waiting",
        &format!("the last task must wait for the two before it: {last}"),
    )
}

async fn work_without_a_conversation_is_resumed_from_its_row(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let task = world.server.task(&world.pm, "post")?;
    let id = task["id"].as_str().unwrap_or_default().to_string();
    check(
        task["sessionId"].is_null(),
        &format!("waiting work has no conversation yet: {task}"),
    )?;
    world.server.ok(
        "POST",
        &format!("/api/sessions/{}/work-tasks/{id}/pause", world.pm),
        Some(json!({})),
    );
    let resumable = |app: &DeskApp, wanted: bool| {
        app.work_board().is_some_and(|board| {
            board
                .tasks
                .iter()
                .any(|task| task.id == id && task.can_resume == wanted)
        })
    };
    stage
        .until("the waiting task paused from another device", |app, _| {
            resumable(app, true)
        })
        .await?;
    stage.shows(&["work-row-resume-", "이어서 하기"], &["work-resume"])?;
    stage.capture("1-waiting-work-paused")?;
    let row = id.clone();
    stage.press(&format!("work-row-resume-{id}"), move |app, cx| {
        app.resume_work(row, cx);
    })?;
    stage
        .until("the task waiting again", |app, _| resumable(app, false))
        .await?;
    stage.shows(&[], &["work-row-resume-"])?;
    let task = world.server.task(&world.pm, "post")?;
    check(
        task["status"] == "waiting",
        &format!("the server must keep it waiting: {task}"),
    )
}

async fn a_result_is_chosen(stage: &mut Stage<'_>, world: &World<'_>) -> Result<(), String> {
    world.provider.release("poster");
    let request = stage.ready_request("시안을 골라 주세요").await?;
    let task = world.server.task(&world.pm, "poster")?;
    let session = task["sessionId"].as_str().unwrap_or_default().to_string();
    stage.shows(
        &[
            POSTER,
            COPY,
            POST,
            "시안을 골라 주세요",
            "따뜻한 색",
            "이걸로 고르기",
        ],
        &["session-question-card"],
    )?;
    stage.capture("2-result-in-the-pm-conversation")?;
    stage.press_row(task["id"].as_str().unwrap_or_default(), &session)?;
    stage.viewing(&session).await?;
    stage
        .until("the task conversation", |app, cx| {
            app.thread_pane.read(cx).session_id.as_deref() == Some(session.as_str())
        })
        .await?;
    check(
        stage.read(|app, cx| app.right_panel_visible(cx) && app.needs_review_count() == 1)?,
        "the list must stay while the center changes",
    )?;
    stage.shows(
        &["work-row-pm", "시안을 골라 주세요"],
        &["session-question-card"],
    )?;
    stage.capture("3-result-in-the-task-conversation")?;
    stage
        .until("the steps the task's AI wrote", |app, cx| {
            let panel = app.diff_pane.read(cx).work_panel.read(cx);
            let todo = panel.todo.read(cx).view();
            todo.session == session
                && todo
                    .plan
                    .as_ref()
                    .is_some_and(|plan| plan.entries.len() == 2)
        })
        .await?;
    let listed = stage.swarm_commands()?;
    check(
        !listed.iter().any(|listed| listed == APP_SWARM),
        &format!("a task conversation cannot split work: {listed:?}"),
    )?;

    let pick = || WorkRequestAction::Answer(WorkAnswer::Pick("option-2".to_string()));
    stage.press_request("pick-option-2", &request, pick())?;
    stage.update(|app, cx| app.act_on_work_request(&request, pick(), cx))?;
    stage
        .until("the answered card closed", |app, _| {
            app.work_requests()
                .cards()
                .iter()
                .all(|card| card.request_id() != request)
        })
        .await?;
    let (server, pm) = (&world.server, world.pm.as_str());
    stage
        .until_real("the poster is done", || server.finished(pm, "poster"))
        .await?;
    let path = format!(
        "/api/sessions/{pm}/work-tasks/{}",
        task["id"].as_str().unwrap_or_default()
    );
    let detail = server.ok("GET", &path, None);
    check(
        detail["result"]["choice"]["id"] == "option-2",
        &format!("the server must keep the chosen option: {detail}"),
    )
}

async fn a_pm_answer_is_counted_while_away(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    check(
        stage.read(|app, _| app.unread_pm_answers() == 0)?,
        "nothing is unread before the PM answers",
    )?;
    world.server.ok(
        "POST",
        &format!("/api/sessions/{}/messages", world.pm),
        Some(json!({"text": "지금 어때"})),
    );
    stage
        .until("one unread PM answer from the live event", |app, _| {
            app.unread_pm_answers() == 1
        })
        .await?;
    stage.capture("4-unread-pm-answer")?;
    stage.press_pm_row()?;
    stage.viewing(&world.pm).await?;
    stage
        .until("the PM answer read", |app, _| app.unread_pm_answers() == 0)
        .await?;
    a_changed_file_is_counted_beside_the_work_list(stage, world).await
}

async fn a_changed_file_is_counted_beside_the_work_list(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let changed = |app: &DeskApp, cx: &gpui::App| app.diff_pane.read(cx).changed_files().len();
    let before = stage.read(changed)?;
    let file = world.provider.root.join("workspace/src/apply.rs");
    std::fs::write(&file, "fn apply() {}\n").map_err(|err| err.to_string())?;
    let pm = world.pm.clone();
    stage.update(|app, cx| app.refresh_active_workspace_inspector(&pm, cx))?;
    stage
        .until("the changed file", |app, cx| changed(app, cx) == before + 1)
        .await?;
    check(
        stage.read(|app, cx| app.diff_pane.read(cx).active_tab == InspectorTab::Work)?,
        "the work list stays open",
    )?;
    stage.shows(&["inspector-tab-work", "inspector-changed-count"], &[])?;
    stage.capture("4-changed-files")?;
    stage.open(&world.plain).await?;
    stage
        .until("the panel opened by changed files", |app, cx| {
            app.right_panel_visible(cx)
        })
        .await?;
    std::fs::remove_file(&file).map_err(|err| err.to_string())
}

async fn a_result_is_sent_back_and_then_approved(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.pm).await?;
    world.provider.release("copy");
    let first = stage.ready_request("문구를 확인해 주세요").await?;
    stage.press_request("write", &first, WorkRequestAction::Write(true))?;
    stage.type_words(&first, "더 짧게")?;
    check(
        stage.read(|app, _| {
            app.work_requests()
                .cards()
                .iter()
                .any(|card| card.request_id() == first && card.typed == "더 짧게")
        })?,
        "typed words must reach the card",
    )?;
    stage.capture("5-asking-for-a-change")?;
    stage.press_request("send-typed", &first, WorkRequestAction::SendTyped)?;
    let second = stage
        .ready_request("줄인 문구를 확인해 주세요")
        .await
        .map_err(|err| {
            let turns: Vec<Value> = world.provider.turns();
            let turns: Vec<&Value> = turns.iter().map(|turn| &turn["when"]).collect();
            let task = world.server.task(&world.pm, "copy");
            format!("{err}; server: {task:?}; turns: {turns:?}")
        })?;
    check(first != second, "a new result must be a new request")?;
    stage.shows(&["봄 모집, 이번 주까지"], &["session-question-card"])?;
    stage.press_request(
        "allow",
        &second,
        WorkRequestAction::Answer(WorkAnswer::Allow),
    )?;
    let provider = world.provider;
    stage
        .until_real("the last task after both answers", || {
            provider.holds("post")
        })
        .await?;
    check(
        world.server.finished(&world.pm, "copy"),
        "an approved result must finish its task",
    )
}

async fn paused_work_resumes_once(stage: &mut Stage<'_>, world: &World<'_>) -> Result<(), String> {
    let task = world.server.task(&world.pm, "post")?;
    let id = task["id"].as_str().unwrap_or_default().to_string();
    let session = task["sessionId"].as_str().unwrap_or_default().to_string();
    stage.press_row(&id, &session)?;
    stage.viewing(&session).await?;
    world.server.ok(
        "POST",
        &format!("/api/sessions/{}/work-tasks/{id}/pause", world.pm),
        Some(json!({})),
    );
    stage
        .until("the task paused from another device", |app, _| {
            app.work_board().is_some_and(|board| {
                board
                    .tasks
                    .iter()
                    .any(|task| task.id == id && task.can_resume)
            })
        })
        .await?;
    stage.shows(&["이어서 하기"], &[])?;
    stage.capture("6-paused")?;
    let before = world.provider.turns().len();
    stage.press("work-resume", |app, cx| app.resume_viewed_work(cx))?;
    stage.update(|app, cx| app.resume_viewed_work(cx))?;
    let provider = world.provider;
    stage
        .until_real("the resumed task", || provider.holds("again"))
        .await?;
    stage
        .cx
        .background_executor()
        .timer(Duration::from_millis(400))
        .await;
    check(
        world.provider.turns().len() == before + 1,
        "resume must start exactly one turn",
    )?;
    world.provider.release("again");
    Ok(())
}

async fn finished_work_is_told_and_not_resumed(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    backend: &Arc<BackendController>,
) -> Result<(), String> {
    let copy = world.server.task(&world.pm, "copy")?;
    let before = world.provider.turns().len();
    backend.resume_work_task(
        world.pm.clone(),
        copy["id"].as_str().unwrap_or_default().to_string(),
    );
    stage
        .until("a plain notice about finished work", |app, _| {
            app.action_notice == Some(("이미 끝난 작업이에요.".to_string(), false))
        })
        .await?;
    check(
        world.provider.turns().len() == before && world.server.finished(&world.pm, "copy"),
        "finished work must stay finished",
    )
}

fn start_archiving(stage: &mut Stage<'_>, session: &str) -> Result<(), String> {
    stage.update(|app, cx| {
        let project = app.active_project_id.clone().unwrap_or_default();
        app.open_task_delete_confirm(&project, session, cx);
    })?;
    stage.shows(&["대화 보관", "보관함으로 옮겨요."], &[])?;
    stage.press("delete-confirm-submit", |app, cx| {
        app.confirm_pending_delete(cx);
    })
}

fn lists_conversation(app: &DeskApp, session: &str) -> bool {
    app.projects.iter().any(|project| {
        project
            .tasks
            .iter()
            .filter_map(|task| task.session_id.as_deref())
            .chain(project.primary_session_id.as_deref())
            .any(|listed| listed == session)
    })
}

async fn an_unopened_conversation_with_work_comes_back(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.plain).await?;
    ask_to_archive(stage, world, &world.pm, &[POST]).await?;
    stage.press("work-archive-cancel", |app, cx| {
        app.act_on_archive_card(ArchiveAction::Close, cx);
    })?;
    stage
        .until("the conversation back in the list", |app, _| {
            lists_conversation(app, &world.pm)
                && app.active_session_id.as_deref() == Some(world.plain.as_str())
        })
        .await?;
    check(
        world.server.session(&world.pm)["archivedAt"].is_null(),
        "asking again must not archive the conversation",
    )
}

async fn a_conversation_without_work_is_archived_at_once(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.helper).await?;
    check(
        stage.read(|app, _| lists_conversation(app, &world.quiet))?,
        "the PM conversation nobody opened must be in the list",
    )?;
    start_archiving(stage, &world.quiet)?;
    check(
        stage.read(|app, _| !lists_conversation(app, &world.quiet))?,
        "a PM conversation must leave the list before its work is read",
    )?;
    let server = &world.server;
    stage
        .until_real("the archived PM conversation", || {
            !server.session(&world.quiet)["archivedAt"].is_null()
        })
        .await?;
    start_archiving(stage, &world.helper)?;
    check(
        stage.read(|app, _| app.active_session_id.as_deref() != Some(world.helper.as_str()))?,
        "a conversation that cannot hold work must leave the center without waiting",
    )?;
    stage
        .until_real("the archived conversation", || {
            !server.session(&world.helper)["archivedAt"].is_null()
        })
        .await?;
    check(
        stage.read(|app, _| !app.archive_card_open())?,
        "a conversation without unfinished work must ask nothing",
    )
}

async fn ask_to_archive(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    session: &str,
    unfinished: &[&str],
) -> Result<(), String> {
    start_archiving(stage, session)?;
    stage
        .until("the question about unfinished work", |app, _| {
            matches!(
                app.archive_card(),
                Some(ArchiveCard::Ask(question))
                    if question.tasks.len() == unfinished.len() && question.step == ArchiveStep::Unfinished
            )
        })
        .await?;
    check(
        world.server.session(session)["archivedAt"].is_null(),
        "asking must not archive the conversation",
    )?;
    stage.shows(unfinished, &[])?;
    stage.shows(
        &[
            &format!("끝나지 않은 작업이 {}개 있어요", unfinished.len()),
            "작업은 계속하고 보관하기",
            "모두 멈추고 보관하기",
        ],
        &[],
    )
}

fn choose(stage: &mut Stage<'_>, choice: UnfinishedWork) -> Result<(), String> {
    let button = match choice {
        UnfinishedWork::Keep => "work-archive-keep",
        UnfinishedWork::Stop => "work-archive-stop",
    };
    stage.press(button, |app, cx| {
        app.act_on_archive_card(ArchiveAction::Choose(choice), cx);
    })
}

async fn answer_unfinished_work(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    session: &str,
    choice: UnfinishedWork,
) -> Result<(), String> {
    choose(stage, choice)?;
    let server = &world.server;
    stage
        .until_real("the archived conversation", || {
            !server.session(session)["archivedAt"].is_null()
        })
        .await?;
    stage
        .until("what happened to the work", |app, _| {
            matches!(app.archive_card(), Some(ArchiveCard::Done { .. }))
                && app.active_session_id.as_deref() != Some(session)
        })
        .await
}

async fn kept_work_still_asks_after_its_conversation_is_archived(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    an_unopened_conversation_with_work_comes_back(stage, world).await?;
    stage.open(&world.pm).await?;
    let request = stage.ready_request("올릴 글을 확인해 주세요").await?;
    ask_to_archive(stage, world, &world.pm, &[POST]).await?;
    stage.capture("8-unfinished-work")?;
    answer_unfinished_work(stage, world, &world.pm, UnfinishedWork::Keep).await?;
    stage.shows(&["대화를 보관했어요.", "작업 1개는 계속하고 있어요."], &[])?;
    stage.capture("9-kept")?;
    stage.press("work-archive-close", |app, cx| {
        app.act_on_archive_card(ArchiveAction::Close, cx);
    })?;
    an_archived_conversation_still_shows_its_work(stage, world).await?;
    let task = world.server.task(&world.pm, "post")?;
    check(
        task["reason"] != "user",
        &format!("keeping the work must not stop it: {task}"),
    )?;
    let session = task["sessionId"].as_str().unwrap_or_default().to_string();
    stage.update(|app, cx| {
        app.center_mode = CenterMode::Confirm;
        cx.notify();
    })?;
    stage
        .until("the kept request in the inbox", |app, cx| {
            app.inbox_pane.read(cx).filtered_items().iter().any(|item| {
                item.is_actionable() && item.session_id.as_deref() == Some(session.as_str())
            })
        })
        .await?;
    let place = format!("work-panel · {POST}");
    stage.shows(
        &["작업에서 확인할 일", "올릴 글을 확인해 주세요", &place],
        &["inbox-approve", "inbox-deny", "inbox-dismiss"],
    )?;
    stage.capture("10-kept-in-the-inbox")?;
    stage.press(&format!("inbox-work-{request}"), |app, cx| {
        app.select_session(session.clone(), cx);
    })?;
    stage.viewing(&session).await?;
    let shown = stage.ready_request("올릴 글을 확인해 주세요").await?;
    check(shown == request, "the inbox must open the same request")?;
    stage.capture("11-kept-work")?;
    stage.press_request(
        "allow",
        &request,
        WorkRequestAction::Answer(WorkAnswer::Allow),
    )?;
    let (server, pm) = (&world.server, world.pm.as_str());
    stage
        .until_real("the kept task is done", || server.finished(pm, "post"))
        .await
}

async fn archiving_a_conversation_can_stop_its_work(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.plain).await?;
    let refused = stage.send_draft("/swarm 여름 안내 준비").await?;
    check(refused.is_none(), &format!("the plan request: {refused:?}"))?;
    let waited = stage
        .until("the second plan", |app, _| proposed_plan(app).is_some())
        .await;
    let asked = world.provider.turn("여름 안내 준비").unwrap_or_default();
    waited.map_err(|err| format!("{err}: {asked}"))?;
    approve_plan(stage)?;
    let provider = world.provider;
    let working = stage
        .until_real("the second work", || {
            provider.holds("guide") && provider.holds("photo")
        })
        .await;
    working.map_err(|err| world.explain(&err, &world.plain))?;
    ask_to_archive(stage, world, &world.plain, &[GUIDE, PHOTO]).await?;
    answer_unfinished_work(stage, world, &world.plain, UnfinishedWork::Stop).await?;
    stage.shows(
        &[
            "대화를 보관했어요.",
            "작업 2개를 모두 멈췄어요.",
            "보관함 열기",
        ],
        &[],
    )?;
    stage.capture("12-stopped")?;
    for name in ["guide", "photo"] {
        let stopped = world.server.task(&world.plain, name)?;
        check(
            stopped["status"] == "paused" && stopped["reason"] == "user",
            &format!("the unfinished task must be stopped by the person: {stopped}"),
        )?;
    }
    let slot = stage.read(|app, _| app.session_slot.clone())?;
    stage.update(|app, cx| app.navigate_home(&slot, cx))?;
    stage.press("work-archive-open", |app, cx| {
        app.act_on_archive_card(ArchiveAction::OpenArchive, cx);
    })?;
    check(
        stage.read(|app, _| !app.archive_card_open() && app.show_global_search_modal)?,
        "the archive must open and the card must close",
    )?;
    let project = world.server.session(&world.plain)["projectId"].clone();
    let archived = world.server.ok(
        "GET",
        &format!(
            "/api/projects/{}/sessions/archived",
            project.as_str().unwrap_or_default()
        ),
        None,
    );
    let count = archived["sessions"].as_array().map_or(0, Vec::len);
    check(
        count >= 2,
        &format!("the server must keep both conversations: {archived}"),
    )?;
    let listed = stage
        .until("the archived conversations", |app, cx| {
            app.global_search_modal.read(cx).directory_count() == Some(count)
        })
        .await;
    let seen = stage.read(|app, cx| app.global_search_modal.read(cx).directory_count())?;
    listed.map_err(|err| format!("{err}: {seen:?} of {archived}"))?;
    stage.shows(&["봄 모집", "나누지 않은 대화"], &[])?;
    stage.capture("13-archive")?;
    let at = stage
        .read(|app, cx| {
            app.global_search_modal
                .read(cx)
                .directory_position(&world.plain)
        })?
        .ok_or("the archived conversation is not in the list")?;
    let project = world.server.project_of(&world.plain);
    let (viewed, session) = (project.clone(), world.plain.clone());
    stage.press(&format!("directory-row-{at}"), move |app, cx| {
        app.show_global_search_modal = false;
        app.view_archived_session(&viewed, &session, cx);
    })?;
    stage
        .until("the conversation opened from the archive", |app, cx| {
            app.center_mode == CenterMode::Project
                && app.active_project_id.as_deref() == Some(project.as_str())
                && app.active_session_id.as_deref() == Some(world.plain.as_str())
                && app.thread_pane.read(cx).is_session_archived()
        })
        .await
}

async fn work_of_an_archived_conversation_can_be_controlled(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let (server, provider) = (&world.server, world.provider);
    for (order, hold) in [
        ("61-guide-again", "guide-again"),
        ("62-guide-once-more", "guide-once-more"),
    ] {
        provider.rule(order, "이어서", json!([{"hold": hold}]), "이어서 썼어요.");
    }
    stage
        .until(
            "the stopped work of the archived conversation",
            |app, cx| {
                app.right_panel_visible(cx)
                    && app.thread_pane.read(cx).is_session_archived()
                    && app.work_board().is_some_and(|board| {
                        board.session_id == world.plain
                            && board.tasks.len() == 2
                            && board.tasks.iter().all(|task| task.can_resume)
                    })
            },
        )
        .await?;
    stage.shows(&[GUIDE, PHOTO], &["thread-send-btn"])?;
    stage.capture("14-stopped-in-the-archived-conversation")?;
    let task = server.task(&world.plain, "guide")?;
    let id = task["id"].as_str().unwrap_or_default().to_string();
    let session = task["sessionId"].as_str().unwrap_or_default().to_string();
    stage.press_row(&id, &session)?;
    stage.viewing(&session).await?;
    stage
        .until("the stopped work", |app, cx| {
            let pane = app.thread_pane.read(cx);
            pane.displayed_session_id.as_deref() == Some(session.as_str())
                && !pane.is_session_archived()
        })
        .await?;
    stage.press("work-resume", |app, cx| app.resume_viewed_work(cx))?;
    stage
        .until_real("the work started again", || provider.holds("guide-again"))
        .await?;
    stage
        .until("the button that stops the work", |app, cx| {
            app.thread_pane.read(cx).can_stop_composer_turn()
        })
        .await?;
    stage.capture("15-started-again")?;
    stage.press("thread-send-btn", |app, cx| {
        app.thread_pane
            .update(cx, |pane, cx| pane.stop_active_working_turn(cx));
    })?;
    let stopped = stage
        .until("the work stopped again", |app, _| {
            app.work_board().is_some_and(|board| {
                board
                    .task_for_session(&session)
                    .is_some_and(|task| task.state == WorkState::Paused && task.can_resume)
            })
        })
        .await;
    stopped.map_err(|err| world.explain(&err, &world.plain))?;
    provider.release("guide-again");
    stage.press("work-resume", |app, cx| app.resume_viewed_work(cx))?;
    stage
        .until_real("the work started once more", || {
            provider.holds("guide-once-more")
        })
        .await?;
    check(
        !server.session(&world.plain)["archivedAt"].is_null(),
        "using the work must leave its conversation archived",
    )
}

async fn ask_to_remove(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    project: &str,
    unfinished: &[&str],
) -> Result<(), String> {
    stage.update(|app, cx| app.open_project_delete_confirm(project, cx))?;
    stage.press("delete-confirm-submit", |app, cx| {
        app.confirm_pending_delete(cx);
    })?;
    let asked = stage
        .until("the question about the project's work", |app, _| {
            matches!(
                app.archive_card(),
                Some(ArchiveCard::Ask(question))
                    if question.step == ArchiveStep::Unfinished
                        && question.tasks.len() == unfinished.len()
            )
        })
        .await;
    let seen = stage.read(|app, _| {
        format!(
            "{:?} {:?} {:?}",
            app.archive_card(),
            app.action_notice,
            app.server_error
        )
    })?;
    asked.map_err(|err| format!("{err}: {seen}"))?;
    check(
        world.server.lists(project),
        "asking must not remove the project",
    )?;
    stage.shows(unfinished, &[])?;
    stage.shows(
        &[
            &format!(
                "이 프로젝트에 끝나지 않은 작업이 {}개 있어요",
                unfinished.len()
            ),
            "작업은 계속하고 프로젝트 제거하기",
            "모두 멈추고 프로젝트 제거하기",
        ],
        &[],
    )
}

async fn removes(stage: &mut Stage<'_>, world: &World<'_>, project: &str) -> Result<(), String> {
    stage
        .until("the removed project", |app, _| {
            matches!(app.archive_card(), Some(ArchiveCard::Done { .. }))
                && app.projects.iter().all(|row| row.id != project)
        })
        .await?;
    check(
        !world.server.lists(project),
        "the server must drop the project",
    )
}

async fn removing_a_project_can_leave_its_work_going(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let project = world.server.project_of(&world.plain);
    ask_to_remove(stage, world, &project, &[GUIDE]).await?;
    stage.shows(&["보관한 대화의 작업"], &[])?;
    stage.capture("17-project-with-work-of-an-archived-conversation")?;
    choose(stage, UnfinishedWork::Keep)?;
    removes(stage, world, &project).await?;
    let kept = world.server.task(&world.plain, "guide")?;
    check(
        kept["status"] == "running",
        &format!("keeping the work must leave it running: {kept}"),
    )?;
    stage.shows(
        &["프로젝트를 목록에서 뺐어요.", "작업 1개는 멈추지 않았어요."],
        &["work-archive-open"],
    )?;
    stage.capture("18-project-removed-and-work-kept")?;
    world.provider.release("guide-once-more");
    stage.press("work-archive-close", |app, cx| {
        app.act_on_archive_card(ArchiveAction::Close, cx);
    })
}

async fn removing_a_project_can_stop_all_its_work(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    stage.open(&world.late).await?;
    let refused = stage.send_draft("/swarm 가을 안내 준비").await?;
    check(refused.is_none(), &format!("the plan request: {refused:?}"))?;
    stage
        .until("the third plan", |app, _| proposed_plan(app).is_some())
        .await?;
    approve_plan(stage)?;
    let provider = world.provider;
    let working = stage
        .until_real("the third work", || {
            provider.holds("leaves") && provider.holds("map")
        })
        .await;
    working.map_err(|err| world.explain(&err, &world.late))?;
    let server = &world.server;
    let still_running = || {
        ["leaves", "map"].iter().all(|name| {
            server
                .task(&world.late, name)
                .is_ok_and(|task| task["status"] == "running")
        })
    };
    stage.until_real("running work", still_running).await?;
    let project = server.project_of(&world.late);
    ask_to_remove(stage, world, &project, &[LEAVES, MAP]).await?;
    check(still_running(), "asking must not stop the work")?;
    stage.capture("19-project-with-unfinished-work")?;
    choose(stage, UnfinishedWork::Stop)?;
    removes(stage, world, &project).await?;
    for name in ["leaves", "map"] {
        let stopped = server.task(&world.late, name)?;
        check(
            stopped["status"] == "paused" && stopped["reason"] == "user",
            &format!("removing the project must stop its work: {stopped}"),
        )?;
    }
    stage.shows(
        &["프로젝트를 목록에서 뺐어요.", "작업 2개를 모두 멈췄어요."],
        &["work-archive-open"],
    )?;
    stage.capture("20-project-removed-and-work-stopped")
}

async fn an_archived_conversation_still_shows_its_work(
    stage: &mut Stage<'_>,
    world: &World<'_>,
) -> Result<(), String> {
    let post = world.server.task(&world.pm, "post")?;
    stage.open(&world.pm).await?;
    stage
        .until("the work of the archived conversation", |app, cx| {
            let pane = app.thread_pane.read(cx);
            pane.displayed_session_id.as_deref() == Some(world.pm.as_str())
                && pane.is_session_archived()
                && app.right_panel_visible(cx)
                && app.work_board().is_some_and(|board| {
                    board.session_id == world.pm
                        && board
                            .tasks
                            .iter()
                            .any(|task| post["id"] == task.id.as_str())
                })
        })
        .await?;
    stage.shows(&[POST], &["thread-send-btn", "todo-add"])?;
    stage.capture("16-archived-conversation-keeps-its-work")
}

async fn narrow_window_folds_the_panel(stage: &mut Stage<'_>) -> Result<(), String> {
    stage.resize(SIDE_PANEL_MIN_WINDOW - 1.0).await?;
    check(
        stage.read(|app, cx| app.work_panel_folded(cx) && !app.right_panel_visible(cx))?,
        "a narrow window must close the panel",
    )?;
    let panel = stage.read(|app, cx| app.diff_pane.read(cx).work_panel.clone())?;
    stage.press("work-back-to-pm", move |_, cx| {
        panel.update(cx, |panel, cx| panel.open_pm_conversation(cx));
    })?;
    stage
        .until("the PM conversation in a narrow window", |app, cx| {
            app.work_panel_folded(cx)
                && app.active_session_id == app.thread_pane.read(cx).session_id
        })
        .await?;
    stage.press("work-brief-bar", |app, cx| app.open_work_panel(cx))?;
    check(
        stage.read(|app, cx| app.folded_work_list_visible(cx))?,
        "the summary line must unfold the list in the conversation",
    )?;
    stage.shows(&["work-row-pm"], &[])?;
    stage.capture("7-narrow")?;
    stage.header_button_leads_to_the_changes_and_back()?;
    stage.resize(SIDE_PANEL_MIN_WINDOW).await?;
    check(
        stage.read(|app, cx| app.right_panel_visible(cx) && !app.work_panel_folded(cx))?,
        "the panel must come back at the full width",
    )
}

async fn the_choices_are_still_there_after_a_restart(
    stage: &mut Stage<'_>,
    world: &World<'_>,
    backend: &Arc<BackendController>,
    journey: &Journey,
) -> Result<(), String> {
    let removed = [&world.plain, &world.late].map(|session| world.server.project_of(session));
    journey.stop_server();
    let base_url = start_isolated_server(journey, HOST_TOKEN, true);
    let server = Server {
        base_url: &base_url,
    };
    for conversation in [&world.pm, &world.plain, &world.helper, &world.quiet] {
        check(
            !server.session(conversation)["archivedAt"].is_null(),
            "an archived conversation must stay archived",
        )?;
    }
    for name in ["leaves", "map"] {
        let stopped = server.task(&world.late, name)?;
        check(
            stopped["status"] == "paused" && stopped["reason"] == "user",
            &format!("stopped work must not start again by itself: {stopped}"),
        )?;
    }
    check(
        !removed.iter().any(|project| server.lists(project)),
        "a removed project must stay out of the server's list",
    )?;
    let root = &world.provider.root;
    output_of("git", root, &["clone", "-q", "workspace", "later"]);
    let place = root.join("later").display().to_string();
    let added = server.ok(
        "POST",
        "/api/projects",
        Some(json!({"name": "later", "path": place})),
    );
    let config = DeskConfig::new(&base_url, HOST_TOKEN).map_err(|err| err.to_string())?;
    backend.connect_client(DeskClient::new(config).map_err(|err| err.to_string())?);
    stage
        .until("the project added after the restart", |app, _| {
            app.projects
                .iter()
                .any(|row| added["project"]["id"] == row.id.as_str())
        })
        .await?;
    check(
        stage.read(|app, _| app.projects.iter().all(|row| !removed.contains(&row.id)))?,
        "a removed project must stay out of the Mac's list",
    )
}

async fn run_journey(
    stage: &mut Stage<'_>,
    backend: &Arc<BackendController>,
    world: &World<'_>,
    journey: &Journey,
) -> Result<(), String> {
    nothing_shows_while_the_server_flag_is_off(stage, world).await?;
    println!("work_panel_journey: flag off PASSED");
    the_flag_turns_the_feature_on(stage, world, backend).await?;
    other_conversations_keep_the_provider_command(stage, world).await?;
    println!("work_panel_journey: provider command outside the PM conversation PASSED");
    todos::todos_live_in_the_panel(stage, world).await?;
    println!("work_panel_journey: todos in the panel PASSED");
    a_plan_is_asked_and_approved(stage, world).await?;
    println!("work_panel_journey: plan and approve PASSED");
    work_without_a_conversation_is_resumed_from_its_row(stage, world).await?;
    println!("work_panel_journey: resume from the row PASSED");
    a_result_is_chosen(stage, world).await?;
    println!("work_panel_journey: choose a result PASSED");
    a_pm_answer_is_counted_while_away(stage, world).await?;
    println!("work_panel_journey: unread PM answer PASSED");
    a_result_is_sent_back_and_then_approved(stage, world).await?;
    println!("work_panel_journey: send back and approve PASSED");
    paused_work_resumes_once(stage, world).await?;
    println!("work_panel_journey: resume once PASSED");
    finished_work_is_told_and_not_resumed(stage, world, backend).await?;
    println!("work_panel_journey: finished work PASSED");
    narrow_window_folds_the_panel(stage).await?;
    println!("work_panel_journey: narrow window PASSED");
    a_conversation_without_work_is_archived_at_once(stage, world).await?;
    println!("work_panel_journey: archive without work PASSED");
    kept_work_still_asks_after_its_conversation_is_archived(stage, world).await?;
    println!("work_panel_journey: archive and keep the work PASSED");
    archiving_a_conversation_can_stop_its_work(stage, world).await?;
    println!("work_panel_journey: archive and stop the work PASSED");
    work_of_an_archived_conversation_can_be_controlled(stage, world).await?;
    println!("work_panel_journey: control the work of an archived conversation PASSED");
    removing_a_project_can_leave_its_work_going(stage, world).await?;
    println!("work_panel_journey: remove a project and keep its work PASSED");
    removing_a_project_can_stop_all_its_work(stage, world).await?;
    println!("work_panel_journey: remove a project and stop its work PASSED");
    the_choices_are_still_there_after_a_restart(stage, world, backend, journey).await?;
    println!("work_panel_journey: still there after a restart PASSED");
    Ok(())
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-pm-split-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let provider = Provider::install(&journey.root);
    seed_settings(&journey.root.join("data"), &journey.root.join("bin/claude"));
    let base_url = start_isolated_server(&journey, HOST_TOKEN, true);
    let World {
        pm,
        plain,
        late,
        helper,
        quiet,
        ..
    } = create_world(&base_url, &provider);

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(runtime, ui_tx));
    backend.connect_client(
        DeskClient::new(DeskConfig::new(&base_url, HOST_TOKEN).expect("config")).expect("client"),
    );
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = <Args as clap::Parser>::parse_from(["desk-gpui"]);
    let completed = Arc::new(AtomicBool::new(false));
    let completed_in_app = Arc::clone(&completed);
    let journey_in_app = Arc::clone(&journey);

    gpui::Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut gpui::App| {
            cx.bind_keys(build_app_keybindings());
            let app_backend = Arc::clone(&backend);
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::new(px(-20000.0), px(-20000.0)),
                            size(px(1440.0), px(WINDOW_HEIGHT)),
                        ))),
                        titlebar: Some(platform_titlebar_options()),
                        show: false,
                        focus: false,
                        ..Default::default()
                    },
                    move |window, cx| {
                        cx.new(|cx| {
                            DeskApp::new(
                                window,
                                cx,
                                &args,
                                app_backend,
                                bench,
                                ui_rx,
                                None,
                                ConnectionMode::Local {
                                    is_standalone: true,
                                    identity: None,
                                },
                                Some(HostMode::Normal),
                                None,
                            )
                        })
                    },
                )
                .expect("open hidden window");
            let app = handle.entity(cx).expect("app entity");
            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut stage = Stage {
                    cx,
                    window: handle.into(),
                    app,
                };
                let world = World {
                    server: Server {
                        base_url: &base_url,
                    },
                    provider: &provider,
                    pm,
                    plain,
                    late,
                    helper,
                    quiet,
                };
                let outcome = run_journey(&mut stage, &backend, &world, &journey_in_app).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("work_panel_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("work_panel_journey: PASSED");
                let _ = stage.cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the work panel journey completed");
        std::process::exit(1);
    }
}
