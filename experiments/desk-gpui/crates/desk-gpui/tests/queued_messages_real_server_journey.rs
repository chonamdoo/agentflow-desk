use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::project_home_confirm::PreSendReadiness;
use crate::scenarios::session_question_answer_real_server_journey::{
    HOST_TOKEN, Journey, draw_window, http_json, make_temp_dir, seed_settings,
    start_isolated_server, wait_for,
};
use crate::thread_pane::ThreadRoleKind;
use crate::thread_pane::unsent_message::{UnsentMessage, UnsentState};
use crate::{CenterMode, DeskApp, build_app_keybindings, platform_titlebar_options};

const WAIT: Duration = Duration::from_secs(30);
const MODEL: &str = "claude-sonnet-4-6";
const HOLDS: [(&str, &str); 6] = [
    ("로그인 화면을 고쳐 줘", "login"),
    ("결제 화면을 고쳐 줘", "pay"),
    ("검색 화면을 고쳐 줘", "search"),
    ("알림을 정리해 줘", "alarm"),
    ("안내 글을 써 줘", "guide"),
    ("표를 만들어 줘", "table"),
];
const HELLO: &str = "안녕하세요";
const FAILS: &str = "표를 만들어 줘";

const FAKE_CLAUDE: &str = r##"#!__PY__
import json, os, sys, time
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
prompt = argv[argv.index("-p") + 1]
said = prompt.rsplit("\n[User Message]\n", 1)[-1].strip()
sid = "claude-%d" % os.getpid()
part = os.path.join(log, "said-%020d-%d.part" % (time.time_ns(), os.getpid()))
open(part, "w").write(said)
os.replace(part, part[:-5] + ".txt")
emit({"type": "system", "subtype": "init", "session_id": sid})
for when, hold in json.loads('''__HOLDS__'''):
    if when in said:
        open(os.path.join(log, "ready-" + hold), "w").write("1")
        deadline = time.time() + 60
        while not os.path.exists(os.path.join(log, "go-" + hold)) and time.time() < deadline:
            time.sleep(0.03)
if "__FAILS__" in said:
    emit({"type": "result", "subtype": "error_during_execution", "is_error": True, "session_id": sid, "result": "stopped by the test"})
    sys.exit(1)
text = "네, 알겠어요."
emit({"type": "assistant", "message": {"id": "m-" + sid, "content": [{"type": "text", "text": text}]}})
emit({"type": "result", "subtype": "success", "session_id": sid, "result": text})
"##;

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
    logs: PathBuf,
}

impl Provider {
    fn install(root: &Path) -> Self {
        let logs = root.join("logs");
        for folder in [&logs, &root.join("bin"), &root.join("data")] {
            std::fs::create_dir_all(folder).expect("mkdir");
        }
        let python = output_of(
            "python3",
            root,
            &["-c", "import sys; print(sys.executable)"],
        );
        let program = root.join("bin/claude");
        let body = FAKE_CLAUDE
            .replace("__PY__", &python)
            .replace("__MODEL__", MODEL)
            .replace("__HOLDS__", &json!(HOLDS).to_string())
            .replace("__FAILS__", FAILS)
            .replace("__LOG__", &logs.display().to_string());
        std::fs::write(&program, body).expect("write claude");
        std::fs::set_permissions(&program, std::fs::Permissions::from_mode(0o755))
            .expect("chmod claude");
        Self { logs }
    }

    fn release(&self, hold: &str) {
        std::fs::write(self.logs.join(format!("go-{hold}")), "1").expect("release");
    }

    fn holds(&self, hold: &str) -> bool {
        self.logs.join(format!("ready-{hold}")).exists()
    }

    fn heard(&self) -> Vec<String> {
        let mut files: Vec<PathBuf> = std::fs::read_dir(&self.logs)
            .expect("read logs")
            .flatten()
            .map(|entry| entry.path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "txt"))
            .collect();
        files.sort();
        files
            .iter()
            .map(|path| std::fs::read_to_string(path).expect("read said"))
            .filter(|said| said != HELLO)
            .collect()
    }
}

struct World {
    base_url: String,
    provider: Provider,
    talks: Vec<String>,
}

impl World {
    fn ok(&self, method: &str, path: &str, body: Option<Value>) -> Value {
        let (status, value) = http_json(&self.base_url, method, path, HOST_TOKEN, body.as_ref());
        assert!((200..300).contains(&status), "{path}: {status} {value}");
        value
    }

    fn session(&self, id: &str) -> Value {
        self.ok("GET", &format!("/api/sessions/{id}"), None)["session"].clone()
    }

    fn queue(&self, id: &str) -> Vec<String> {
        self.ok("GET", &format!("/api/sessions/{id}/queue"), None)["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|message| {
                message["input"]["text"]
                    .as_str()
                    .unwrap_or_default()
                    .to_string()
            })
            .collect()
    }

    fn heard_once(&self, said: &str) -> bool {
        self.provider
            .heard()
            .iter()
            .filter(|heard| *heard == said)
            .count()
            == 1
    }

    fn never_heard(&self, said: &str) -> bool {
        !self.provider.heard().iter().any(|heard| heard == said)
    }
}

fn create_world(root: &Path, base_url: String, provider: Provider) -> World {
    let mut world = World {
        base_url,
        provider,
        talks: Vec::new(),
    };
    let models = world.ok(
        "POST",
        "/api/providers/claude/refresh-models",
        Some(json!({})),
    );
    assert!(models.to_string().contains(MODEL), "models: {models}");
    let workspace = root.join("workspace");
    std::fs::create_dir_all(&workspace).expect("mkdir workspace");
    output_of("git", &workspace, &["init", "-q", "-b", "main"]);
    let created = world.ok(
        "POST",
        "/api/projects",
        Some(json!({"name": "reading-club", "path": workspace.display().to_string()})),
    );
    let project = created["project"]["id"].as_str().expect("project id");
    for title in ["모임 준비", "멈춘 대화", "보관한 대화"] {
        let created = world.ok(
            "POST",
            "/api/sessions",
            Some(json!({
                "projectId": project, "provider": "claude", "model": MODEL,
                "autonomy": "supervised", "role": "pm", "title": title
            })),
        );
        let id = created["sessionId"]
            .as_str()
            .or_else(|| created["session"]["id"].as_str())
            .expect("session id");
        world.ok(
            "POST",
            &format!("/api/sessions/{id}/messages"),
            Some(json!({"text": HELLO})),
        );
        world.talks.push(id.to_string());
    }
    let deadline = Instant::now() + WAIT;
    while world
        .talks
        .iter()
        .any(|id| world.session(id)["status"] != "idle")
    {
        assert!(Instant::now() < deadline, "every conversation must answer");
        std::thread::sleep(Duration::from_millis(50));
    }
    world
}

fn check(passed: bool, label: &str) -> Result<(), String> {
    passed.then_some(()).ok_or_else(|| label.to_string())
}

fn unsent(app: &DeskApp, cx: &gpui::App) -> Vec<(String, String, UnsentMessage)> {
    app.thread_pane
        .read(cx)
        .items
        .iter()
        .filter_map(|item| match &item.role_kind {
            ThreadRoleKind::Unsent(unsent) => {
                Some((item.id.clone(), item.body.clone(), unsent.as_ref().clone()))
            }
            _ => None,
        })
        .collect()
}

fn waiting(app: &DeskApp, cx: &gpui::App) -> Vec<(String, UnsentState)> {
    unsent(app, cx)
        .into_iter()
        .map(|(_, body, unsent)| (body, unsent.state))
        .collect()
}

fn as_waiting(bodies: &[&str], state: UnsentState) -> Vec<(String, UnsentState)> {
    bodies
        .iter()
        .map(|body| (body.to_string(), state))
        .collect()
}

fn sent(app: &DeskApp, cx: &gpui::App) -> Vec<String> {
    app.thread_pane
        .read(cx)
        .items
        .iter()
        .filter(|item| item.role_kind == ThreadRoleKind::User && item.body != HELLO)
        .map(|item| item.body.clone())
        .collect()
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
        let done = wait_for(self.cx, label, WAIT, |cx| {
            app.read_with(cx, &reached).map_err(|err| err.to_string())
        })
        .await;
        let Err(err) = done else {
            return Ok(());
        };
        let state = self.read(|app, cx| {
            let pane = app.thread_pane.read(cx);
            format!(
                "active={:?} project={:?} shown={:?} loading={} status={} sent={:?} waiting={:?} draft={:?} error={:?} notice={:?}",
                app.active_session_id,
                app.active_project_id,
                pane.displayed_session_id,
                pane.loading,
                pane.session_status,
                sent(app, cx),
                waiting(app, cx),
                pane.composer.text(),
                pane.error_message,
                app.action_notice
            )
        })?;
        Err(format!("{err}: {state}"))
    }

    async fn until_real(
        &mut self,
        label: &str,
        mut reached: impl FnMut() -> bool,
    ) -> Result<(), String> {
        wait_for(self.cx, label, WAIT, |_| Ok(reached())).await
    }

    async fn open(&mut self, session: &str) -> Result<(), String> {
        let target = session.to_string();
        self.update(|app, cx| {
            app.center_mode = CenterMode::Project;
            app.select_session(target.clone(), cx);
        })?;
        self.until("the opened conversation", |app, cx| {
            let pane = app.thread_pane.read(cx);
            app.active_session_id.as_deref() == Some(session)
                && pane.displayed_session_id.as_deref() == Some(session)
                && !pane.loading
        })
        .await
    }

    async fn say(&mut self, text: &str) -> Result<(), String> {
        self.until("a composer that can send", |app, cx| {
            let pane = app.thread_pane.read(cx);
            pane.can_send() && !pane.sending()
        })
        .await?;
        self.type_draft(text)?;
        self.press_enter()?;
        let left = self.read(|app, cx| app.thread_pane.read(cx).composer.text().to_string())?;
        check(
            left.is_empty(),
            &format!("the sent words must leave the composer: {left:?}"),
        )
    }

    fn type_draft(&mut self, text: &str) -> Result<(), String> {
        self.update(|app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.composer.clear();
                pane.composer.replace_text_in_range(None, text);
                cx.notify();
            });
        })
    }

    fn press_enter(&mut self) -> Result<(), String> {
        let pane = self.read(|app, _| app.thread_pane.clone())?;
        self.window
            .update(self.cx, |_, window, cx| {
                pane.update(cx, |pane, cx| pane.focus_composer(window, cx));
                window.draw(cx).clear();
                let enter = gpui::Keystroke {
                    modifiers: gpui::Modifiers::default(),
                    key: "enter".to_string(),
                    key_char: None,
                };
                window.dispatch_keystroke(enter, cx);
            })
            .map_err(|err| err.to_string())
    }

    fn id_of(&mut self, body: &str) -> Result<String, String> {
        self.read(|app, cx| {
            unsent(app, cx)
                .into_iter()
                .find(|(_, words, _)| words == body)
                .map(|(id, _, _)| id)
        })?
        .ok_or_else(|| format!("{body} is not waiting"))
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
    fn press(
        &mut self,
        id: &str,
        _: impl FnOnce(&mut DeskApp, &mut gpui::Context<DeskApp>),
    ) -> Result<(), String> {
        use gpui::{
            Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
        };
        let nodes = self.observe()?;
        let node = nodes
            .iter()
            .rev()
            .find(|node| node.id.as_deref().is_some_and(|seen| seen.starts_with(id)))
            .ok_or_else(|| format!("{id} is not on screen"))?;
        let position = node.bounds.intersect(&node.clip).center();
        let modifiers = Modifiers::default();
        let button = MouseButton::Left;
        let events = [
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
        ];
        self.window
            .update(self.cx, |_, window, cx| {
                for event in events {
                    window.observe_dispatch_event(event, cx);
                }
            })
            .map_err(|err| err.to_string())?;
        println!("queued_messages_real_server_journey: clicked {id}");
        Ok(())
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
            nodes.iter().any(|node| {
                if wanted.is_ascii() {
                    return node.id.as_deref().is_some_and(|id| id.starts_with(wanted));
                }
                node.text
                    .as_ref()
                    .is_some_and(|text| text.text.contains(wanted))
            })
        };
        for text in wanted {
            check(found(text), &format!("{text} must be on screen"))?;
        }
        for text in hidden {
            check(!found(text), &format!("{text} must not be on screen"))?;
        }
        Ok(())
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn shows(&mut self, _: &[&str], _: &[&str]) -> Result<(), String> {
        draw_window(self.window, self.cx)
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

    fn press_cancel(&mut self, body: &str) -> Result<(), String> {
        let id = self.id_of(body)?;
        self.press("thread-unsent-cancel", |app, cx| {
            app.thread_pane
                .update(cx, |pane, cx| pane.cancel_unsent(&id, cx));
        })
    }

    fn press_return(&mut self, body: &str) -> Result<(), String> {
        let id = self.id_of(body)?;
        self.press("thread-unsent-return", |app, cx| {
            app.thread_pane
                .update(cx, |pane, cx| pane.return_unsent(&id, cx));
        })
    }

    fn press_stop(&mut self) -> Result<(), String> {
        self.press("thread-send-btn", |app, cx| {
            app.thread_pane
                .update(cx, |pane, cx| pane.stop_active_working_turn(cx));
        })
    }
}

fn connect_again(backend: &BackendController, world: &World) -> Result<(), String> {
    let config = DeskConfig::new(&world.base_url, HOST_TOKEN).map_err(|err| err.to_string())?;
    backend.connect_client(DeskClient::new(config).map_err(|err| err.to_string())?);
    Ok(())
}

async fn words_sent_while_answering_wait_and_go_in_order(
    stage: &mut Stage<'_>,
    backend: &BackendController,
    world: &World,
) -> Result<(), String> {
    let talk = &world.talks[0];
    let (first, second, third) = (
        "로그인 화면을 고쳐 줘",
        "버튼 글도 바꿔 줘",
        "끝나면 알려 줘",
    );
    stage.open(talk).await?;
    stage.say(first).await?;
    stage
        .until_real("the first answer", || world.provider.holds("login"))
        .await?;
    stage
        .until("the first words on screen", |app, cx| {
            sent(app, cx) == [first]
        })
        .await?;
    stage.say(second).await?;
    stage.say(third).await?;
    let both = as_waiting(&[second, third], UnsentState::AfterAnswer);
    stage
        .until("two waiting messages", |app, cx| waiting(app, cx) == both)
        .await?;
    check(
        world.queue(talk) == [second, third],
        "the server must keep both messages in order",
    )?;
    stage.shows(
        &["답변이 끝나면 이어서 볼게요", "보내기 취소"],
        &[
            "아직 보내지 않았어요",
            "입력창에 넣기",
            "응답이 끝나면 보낼 수 있습니다",
        ],
    )?;
    stage.capture("queue-1-waiting")?;

    stage.open(&world.talks[1]).await?;
    check(
        stage.read(|app, cx| waiting(app, cx).is_empty())?,
        "another conversation must not show these messages",
    )?;
    stage.open(talk).await?;
    stage
        .until("the messages after coming back", |app, cx| {
            waiting(app, cx) == both
        })
        .await?;

    let before = stage.read(|app, cx| app.thread_pane.read(cx).send_connection())?;
    connect_again(backend, world)?;
    stage
        .until("the messages after connecting again", |app, cx| {
            let now = app.thread_pane.read(cx).send_connection();
            now.is_some() && now != before && waiting(app, cx) == both
        })
        .await?;

    world.provider.release("login");
    stage
        .until("every message sent", |app, cx| {
            sent(app, cx) == [first, second, third]
                && waiting(app, cx).is_empty()
                && app.thread_pane.read(cx).session_status == "idle"
        })
        .await?;
    check(
        world.provider.heard() == [first, second, third] && world.queue(talk).is_empty(),
        "each message must be answered once and in order",
    )?;
    stage.shows(&[third], &["답변이 끝나면 이어서 볼게요", "보내기 취소"])?;
    stage.capture("queue-2-sent")
}

async fn a_waiting_message_can_be_cancelled(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let talk = &world.talks[0];
    let (first, second) = ("결제 화면을 고쳐 줘", "카드 글도 바꿔 줘");
    stage.say(first).await?;
    stage
        .until_real("the answer", || world.provider.holds("pay"))
        .await?;
    stage.say(second).await?;
    stage
        .until("one waiting message", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::AfterAnswer)
        })
        .await?;
    stage.press_cancel(second)?;
    stage
        .until("the cancelled message", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::Cancelled)
        })
        .await?;
    stage
        .until_real("an empty queue", || world.queue(talk).is_empty())
        .await?;
    stage.shows(
        &["보내지 않은 말이에요.", "입력창에 넣기"],
        &["보내기 취소"],
    )?;
    stage.type_draft("쓰던 글")?;
    stage.press_return(second)?;
    stage.press_return(second)?;
    let draft = stage.read(|app, cx| app.thread_pane.read(cx).composer.text().to_string())?;
    check(
        draft == format!("쓰던 글\n\n{second}"),
        &format!("the words must come after the draft, once: {draft:?}"),
    )?;
    stage.capture("queue-3-cancelled")?;
    stage.type_draft("")?;
    world.provider.release("pay");
    stage
        .until("the finished answer", |app, cx| {
            app.thread_pane.read(cx).session_status == "idle"
                && waiting(app, cx) == as_waiting(&[second], UnsentState::Cancelled)
        })
        .await?;
    check(
        world.never_heard(second),
        "a cancelled message must never be sent",
    )
}

async fn a_late_cancel_says_why(
    stage: &mut Stage<'_>,
    backend: &BackendController,
    world: &World,
) -> Result<(), String> {
    let talk = &world.talks[0];
    let (first, second) = ("검색 화면을 고쳐 줘", "목록 글도 바꿔 줘");
    stage.say(first).await?;
    stage
        .until_real("the answer", || world.provider.holds("search"))
        .await?;
    stage.say(second).await?;
    stage
        .until("a message that can be cancelled", |app, cx| {
            unsent(app, cx)
                .iter()
                .any(|(_, body, unsent)| body == second && unsent.can_cancel())
        })
        .await?;
    let late = stage.read(|app, cx| {
        unsent(app, cx)
            .into_iter()
            .find(|(_, body, _)| body == second)
            .and_then(|(_, _, unsent)| unsent.queue_id)
    })?;
    world.provider.release("search");
    stage
        .until("both messages sent", |app, cx| {
            sent(app, cx).ends_with(&[first.to_string(), second.to_string()])
                && app.thread_pane.read(cx).session_status == "idle"
        })
        .await?;
    backend.cancel_queued_message(talk.clone(), late.ok_or("no queue id")?);
    stage
        .until("the reason", |app, _| {
            app.action_notice == Some(("이미 보낸 말이라 취소하지 못했어요.".to_string(), true))
        })
        .await?;
    check(
        world.heard_once(second) && stage.read(|app, cx| sent(app, cx).contains(&second.into()))?,
        "a late cancel must leave the sent message alone",
    )?;
    stage.capture("queue-4-late-cancel")?;
    stage.update(|app, _| app.action_notice = None)
}

async fn stopping_keeps_the_words(stage: &mut Stage<'_>, world: &World) -> Result<(), String> {
    let talk = &world.talks[1];
    let (first, second) = ("알림을 정리해 줘", "소리도 줄여 줘");
    stage.open(talk).await?;
    stage.say(first).await?;
    stage
        .until_real("the answer", || world.provider.holds("alarm"))
        .await?;
    stage.say(second).await?;
    stage
        .until("one waiting message", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::AfterAnswer)
        })
        .await?;
    stage.press_stop()?;
    stage
        .until("the message that was not sent", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::Cancelled)
        })
        .await?;
    stage.shows(
        &["보내지 않은 말이에요.", "입력창에 넣기"],
        &["보내기 취소"],
    )?;
    stage.capture("queue-5-stopped")?;
    stage.open(&world.talks[0]).await?;
    stage.open(talk).await?;
    stage.press_return(second)?;
    let draft = stage.read(|app, cx| app.thread_pane.read(cx).composer.text().to_string())?;
    check(
        draft == second,
        &format!("the words must come back: {draft:?}"),
    )?;
    check(
        world.never_heard(second) && world.queue(talk).is_empty(),
        "a stopped conversation must not send the message",
    )?;
    stage.press_enter()?;
    stage
        .until("the words sent again", |app, cx| {
            sent(app, cx) == [first, second] && app.thread_pane.read(cx).session_status == "idle"
        })
        .await?;
    check(world.heard_once(second), "the words must be sent once")
}

async fn a_failed_answer_keeps_the_words(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let (first, second) = (FAILS, "그림도 넣어 줘");
    stage.say(first).await?;
    stage
        .until_real("the answer", || world.provider.holds("table"))
        .await?;
    stage.say(second).await?;
    stage
        .until("one waiting message", |app, cx| {
            waiting(app, cx).last() == Some(&(second.to_string(), UnsentState::AfterAnswer))
        })
        .await?;
    world.provider.release("table");
    stage
        .until("the message after a failed answer", |app, cx| {
            sent(app, cx).last().is_some_and(|last| last == second)
                && app.thread_pane.read(cx).session_status == "idle"
        })
        .await?;
    check(
        world.heard_once(second),
        "a failed answer must not lose or repeat the message",
    )
}

async fn an_archived_conversation_keeps_the_words(
    stage: &mut Stage<'_>,
    world: &World,
) -> Result<(), String> {
    let talk = &world.talks[2];
    let (first, second) = ("안내 글을 써 줘", "사진도 골라 줘");
    stage.open(talk).await?;
    stage.say(first).await?;
    stage
        .until_real("the answer", || world.provider.holds("guide"))
        .await?;
    stage.say(second).await?;
    stage
        .until("one waiting message", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::AfterAnswer)
        })
        .await?;
    let archive = format!("/api/sessions/{talk}/archive");
    world.ok("POST", &archive, Some(json!({"force": false})));
    stage.open(&world.talks[0]).await?;
    stage.open(talk).await?;
    let left = as_waiting(&[second], UnsentState::LeftOver);
    stage
        .until(
            "the message left in the archived conversation",
            |app, cx| app.thread_pane.read(cx).is_session_archived() && waiting(app, cx) == left,
        )
        .await?;
    stage.shows(&["아직 보내지 않았어요"], &["보내기 취소", "입력창에 넣기"])?;
    stage.capture("queue-6-archived")?;

    world.ok("POST", &format!("/api/sessions/{talk}/unarchive"), None);
    stage
        .until_real("the restored conversation", || {
            world.session(talk)["archivedAt"].is_null()
        })
        .await?;
    stage.open(&world.talks[0]).await?;
    stage.open(talk).await?;
    stage
        .until("the message left after restoring", |app, cx| {
            !app.thread_pane.read(cx).is_session_archived() && waiting(app, cx) == left
        })
        .await?;
    stage.shows(
        &["아직 보내지 않았어요", "보내기 취소"],
        &["답변이 끝나면 이어서 볼게요", "입력창에 넣기"],
    )?;
    stage.capture("queue-7-restored")?;
    stage.press_cancel(second)?;
    stage
        .until("the cancelled message", |app, cx| {
            waiting(app, cx) == as_waiting(&[second], UnsentState::Cancelled)
        })
        .await?;
    stage
        .until_real("an empty queue", || world.queue(talk).is_empty())
        .await?;
    check(
        world.never_heard(second),
        "a message left over must not be sent by itself",
    )
}

async fn a_lost_connection_keeps_the_draft(
    stage: &mut Stage<'_>,
    backend: &BackendController,
    journey: &Journey,
    world: &World,
) -> Result<(), String> {
    if let Some(mut server) = journey.server.lock().unwrap().take() {
        server.kill().map_err(|err| err.to_string())?;
        server.wait().map_err(|err| err.to_string())?;
    }
    let (lost, text) = ("서버가 꺼진 뒤 보낸 글", "연결이 끊겨도 남을 글");
    stage.type_draft(lost)?;
    stage.press_enter()?;
    let reason = "전송 여부를 확인할 수 없어요. 다시 보내기 전에 원래 대화 기록을 확인하세요.";
    stage
        .until("the words and the reason after a failed send", |app, cx| {
            app.thread_pane.read(cx).failed_sends() == [(lost.to_string(), reason.to_string())]
        })
        .await?;
    stage.shows(&[lost, reason], &[])?;
    stage.capture("queue-8-server-gone")?;

    stage.type_draft(text)?;
    connect_again(backend, world)?;
    stage
        .until("the app connecting again", |app, cx| {
            app.thread_pane.read(cx).send_connection().is_none()
        })
        .await?;
    stage.press_enter()?;
    let (draft, readiness) = stage.read(|app, cx| {
        (
            app.thread_pane.read(cx).composer.text().to_string(),
            *app.pre_send_readiness_slot.lock().unwrap(),
        )
    })?;
    check(
        draft == text && readiness == PreSendReadiness::BlockedOffline,
        &format!("the draft and the reason must stay: {draft:?} {readiness:?}"),
    )?;
    stage.shows(&["오프라인 상태예요. 다시 연결한 뒤 보내 주세요."], &[])?;
    stage.capture("queue-9-reconnecting")
}

async fn run_journey(
    stage: &mut Stage<'_>,
    backend: &BackendController,
    journey: &Journey,
    world: &World,
) -> Result<(), String> {
    let passed = |name: &str| println!("queued_messages_real_server_journey: {name} PASSED");
    stage
        .until("the conversation the app opens by itself", |app, cx| {
            !app.projects.is_empty() && app.thread_pane.read(cx).displayed_session_id.is_some()
        })
        .await?;
    words_sent_while_answering_wait_and_go_in_order(stage, backend, world).await?;
    passed("wait and go in order");
    a_waiting_message_can_be_cancelled(stage, world).await?;
    passed("cancel");
    a_late_cancel_says_why(stage, backend, world).await?;
    passed("late cancel");
    stopping_keeps_the_words(stage, world).await?;
    passed("stop");
    a_failed_answer_keeps_the_words(stage, world).await?;
    passed("failed answer");
    an_archived_conversation_keeps_the_words(stage, world).await?;
    passed("archive and restore");
    a_lost_connection_keeps_the_draft(stage, backend, journey, world).await?;
    passed("lost connection");
    Ok(())
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-queued-messages-journey"),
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
    let world = create_world(&journey.root, base_url.clone(), provider);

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
                            size(px(1280.0), px(900.0)),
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
                let outcome = run_journey(&mut stage, &backend, &journey_in_app, &world).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("queued_messages_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("queued_messages_real_server_journey: PASSED");
                let _ = stage.cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the queued messages journey completed");
        std::process::exit(1);
    }
}
