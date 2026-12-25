use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use desk_protocol::{DeskClient, DeskConfig, HostMode, RoomSummary};
use gpui::{
    AnyWindowHandle, AppContext, AsyncApp, Bounds, Entity, Point, WindowBounds, WindowOptions, px,
    size,
};
use serde_json::{Value, json};

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::DeskAssets;
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const HOST_TOKEN: &str = "room-members-journey-token-0123456789abcdef";
const WAIT: Duration = Duration::from_secs(20);

struct Journey {
    root: PathBuf,
    server: Mutex<Option<Child>>,
}

impl Journey {
    fn start() -> (Arc<Self>, String) {
        let root = std::env::temp_dir().join(format!("af-room-members-{}", std::process::id()));
        for folder in ["data", "lock", "bin", "state"] {
            std::fs::create_dir_all(root.join(folder)).expect("create the test folders");
        }
        let claude = root.join("bin/claude");
        std::fs::write(&claude, "#!/bin/sh\necho '2.1.300 (Claude Code)'\n").expect("write claude");
        std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
            .expect("chmod claude");
        std::fs::write(
            root.join("data/settings.json"),
            json!({"setupCompleted": true, "setup": {"completed": true}}).to_string(),
        )
        .expect("write settings.json");
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .args(["--host", "127.0.0.1", "--port", "0", "--data-dir"])
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .env("AFDESK_TOKEN", HOST_TOKEN)
            .env("AFDESK_HOME", root.join("data"))
            .env("AF_DESK_HOME", root.join("data"))
            .env("HOME", root.join("lock"))
            .env_remove("AF_BIN")
            .env_remove("AGY_HOME")
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_TEST_DISCOVERY_BIN_CLAUDE", &claude)
            .env("AFDESK_TEST_DISCOVERY_BIN_CODEX", root.join("absent"))
            .env("AFDESK_TEST_DISCOVERY_BIN_AGY", root.join("absent"))
            .env("AGENT_FLOW_STATE_ROOT", root.join("state"))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .expect("spawn af-desk-server");
        let mut lines = BufReader::new(child.stdout.take().expect("server stdout"));
        let journey = Arc::new(Self {
            root,
            server: Mutex::new(Some(child)),
        });
        let mut line = String::new();
        lines.read_line(&mut line).expect("read the ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready line");
        assert_eq!(ready["ready"], json!(true), "{ready}");
        std::thread::spawn(move || std::io::copy(&mut lines, &mut std::io::sink()));
        (journey, format!("127.0.0.1:{}", ready["port"]))
    }

    fn cleanup(&self) {
        let server = self.server.lock().ok().and_then(|mut slot| slot.take());
        if let Some(mut child) = server {
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl Drop for Journey {
    fn drop(&mut self) {
        self.cleanup();
    }
}

fn http_json(address: &str, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
    let payload = body.map(Value::to_string).unwrap_or_default();
    let mut stream = TcpStream::connect(address).expect("connect to the server");
    stream
        .set_read_timeout(Some(WAIT))
        .expect("set the timeout");
    write!(
        stream,
        "{method} {path} HTTP/1.0\r\nHost: {address}\r\nAuthorization: Bearer {HOST_TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{payload}",
        payload.len()
    )
    .expect("send the request");
    let mut reply = String::new();
    stream.read_to_string(&mut reply).expect("read the reply");
    let (head, body) = reply.split_once("\r\n\r\n").expect("split the reply");
    let status = head.split_whitespace().nth(1).expect("status");
    (
        status.parse().expect("status number"),
        serde_json::from_str(body).unwrap_or(Value::Null),
    )
}

async fn wait_for(
    cx: &mut AsyncApp,
    label: &str,
    timeout: Duration,
    mut done: impl FnMut(&mut AsyncApp) -> Result<bool, String>,
) -> Result<(), String> {
    let started = Instant::now();
    while !done(cx)? {
        if started.elapsed() >= timeout {
            return Err(format!("timed out waiting for {label}"));
        }
        cx.background_executor()
            .timer(Duration::from_millis(25))
            .await;
    }
    Ok(())
}

fn draw_window(window: AnyWindowHandle, cx: &mut AsyncApp) -> Result<(), String> {
    window
        .update(cx, |_, window, cx| {
            window.refresh();
            window.draw(cx).clear();
        })
        .map_err(|err| format!("draw window: {err}"))
}

fn ok(address: &str, method: &str, path: &str, body: Value) -> Value {
    let (status, reply) = http_json(address, method, path, Some(&body));
    assert!(
        matches!(status, 200 | 201),
        "{method} {path}: {status} {reply}"
    );
    reply
}

struct Room {
    address: String,
    id: String,
    bots: [String; 3],
}

impl Room {
    fn create(address: String) -> Self {
        let bots = [
            ("first", "claude"),
            ("second", "a-new-provider"),
            ("third", "codex"),
        ]
        .map(|(slug, provider)| {
            let body = json!({
                "slug": slug, "displayName": slug, "kind": "specialist", "role": "review",
                "autonomyLevel": 1, "agentHarness": provider,
            });
            let reply = ok(&address, "POST", "/api/bots", body);
            let bot = reply.get("bot").unwrap_or(&reply);
            bot["botId"].as_str().expect("botId").to_string()
        });
        let body = json!({
            "name": "봄밤 모임", "mode": "pipeline",
            "coordinatorBotId": bots[0], "memberBotIds": bots,
        });
        let reply = ok(&address, "POST", "/api/rooms", body);
        let room = reply.get("room").unwrap_or(&reply);
        let id = room["roomId"].as_str().expect("roomId").to_string();
        Self { address, id, bots }
    }

    fn change(&self, body: Value) -> (u16, Value) {
        http_json(
            &self.address,
            "PATCH",
            &format!("/api/rooms/{}", self.id),
            Some(&body),
        )
    }

    fn saved(&self) -> (Vec<String>, String) {
        let (status, reply) = http_json(
            &self.address,
            "GET",
            &format!("/api/rooms/{}", self.id),
            None,
        );
        assert_eq!(status, 200, "{reply}");
        let room = reply.get("room").unwrap_or(&reply);
        let members = room["members"]
            .as_array()
            .expect("members")
            .iter()
            .map(|member| {
                member["botId"]
                    .as_str()
                    .or_else(|| member.as_str())
                    .expect("member id")
                    .to_string()
            })
            .collect();
        let coordinator = room["coordinatorBotId"].as_str().expect("coordinator");
        (members, coordinator.to_string())
    }

    fn name(&self) -> String {
        let (status, reply) = http_json(
            &self.address,
            "GET",
            &format!("/api/rooms/{}", self.id),
            None,
        );
        assert_eq!(status, 200, "{reply}");
        let room = reply.get("room").unwrap_or(&reply);
        room["name"].as_str().expect("name").to_string()
    }
}

fn known_room(app: &DeskApp, cx: &gpui::App, id: &str) -> Option<RoomSummary> {
    app.bots_pane.read(cx).room_summary_by_id(id).cloned()
}

struct Editor<'a> {
    cx: &'a mut AsyncApp,
    window: AnyWindowHandle,
    app: &'a Entity<DeskApp>,
}

impl Editor<'_> {
    fn save(&mut self, room: &RoomSummary, members: &[&str]) -> Result<(), String> {
        self.app
            .update(self.cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    pane.choose_room_members(room, members, cx);
                    pane.save_room_members(room, cx);
                });
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)
    }

    fn save_named(
        &mut self,
        room: &RoomSummary,
        members: &[&str],
        name: &str,
    ) -> Result<(), String> {
        self.app
            .update(self.cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    pane.choose_room_members(room, members, cx);
                    pane.type_room_name(name, cx);
                    pane.save_room_members(room, cx);
                });
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)
    }

    fn typed_name(&mut self) -> Result<Option<String>, String> {
        self.app
            .read_with(self.cx, |app, cx| {
                app.bots_pane.read(cx).typed_room_name(cx)
            })
            .map_err(|err| err.to_string())
    }

    async fn settled(&mut self, label: &str) -> Result<(Option<Vec<String>>, String), String> {
        let app = self.app.clone();
        let mut end = (None, String::new());
        wait_for(self.cx, label, WAIT, |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let chosen = pane.chosen_room_members().map(<[String]>::to_vec);
                let error = pane.room_members_error().unwrap_or_default().to_string();
                let done = chosen.is_none() || !error.is_empty();
                end = (chosen, error);
                done
            })
            .map_err(|err| err.to_string())
        })
        .await?;
        draw_window(self.window, self.cx)?;
        Ok(end)
    }

    async fn room_with_coordinator(
        &mut self,
        id: &str,
        coordinator: &str,
    ) -> Result<RoomSummary, String> {
        let app = self.app.clone();
        let mut found = None;
        wait_for(self.cx, "the app to know the coordinator", WAIT, |cx| {
            found = app
                .read_with(cx, |app, cx| known_room(app, cx, id))
                .map_err(|err| err.to_string())?
                .filter(|room| room.coordinator_bot_id.as_deref() == Some(coordinator));
            Ok(found.is_some())
        })
        .await?;
        found.ok_or_else(|| "room".to_string())
    }
}

fn same<T: PartialEq + std::fmt::Debug>(label: &str, left: T, right: T) -> Result<(), String> {
    if left == right {
        Ok(())
    } else {
        Err(format!("{label}: {left:?} is not {right:?}"))
    }
}

fn ids(members: &[&str]) -> Vec<String> {
    members.iter().map(ToString::to_string).collect()
}

async fn reorder(editor: &mut Editor<'_>, room: &Room, known: &RoomSummary) -> Result<(), String> {
    let [first, second, third] = room.bots.each_ref().map(String::as_str);
    editor.save(known, &[third, first, second])?;
    same(
        "the save",
        editor.settled("reorder").await?,
        (None, String::new()),
    )?;
    same(
        "the saved group",
        room.saved(),
        (ids(&[third, first, second]), first.to_string()),
    )
}

async fn remove_first(
    editor: &mut Editor<'_>,
    room: &Room,
    known: &RoomSummary,
) -> Result<(), String> {
    let [_, second, third] = room.bots.each_ref().map(String::as_str);
    editor.save(known, &[second, third])?;
    same(
        "the save",
        editor.settled("remove the first bot").await?,
        (None, String::new()),
    )?;
    same(
        "the saved group",
        room.saved(),
        (ids(&[second, third]), second.to_string()),
    )
}

async fn refused_save(
    editor: &mut Editor<'_>,
    room: &Room,
    known: &RoomSummary,
) -> Result<(), String> {
    let [_, second, third] = room.bots.each_ref().map(String::as_str);
    let mut before = known.clone();
    before.coordinator_bot_id = Some(second.to_string());
    let (status, reply) =
        room.change(json!({"memberBotIds": [second, third], "coordinatorBotId": third}));
    same("another client moves the lead", status, 200).map_err(|err| format!("{err} {reply}"))?;
    editor.save(&before, &[second])?;
    let (chosen, reason) = editor.settled("refused save").await?;
    same("the chosen list", chosen, Some(ids(&[second])))?;
    same(
        "the reason",
        reason.as_str(),
        "그룹을 이끄는 봇이 그사이 바뀌었어요. 다시 저장해 주세요.",
    )?;
    same(
        "the group after a refusal",
        room.saved(),
        (ids(&[second, third]), third.to_string()),
    )?;
    let after = editor.room_with_coordinator(&room.id, third).await?;
    let still_shown = editor
        .app
        .read_with(editor.cx, |app, cx| {
            app.bots_pane
                .read(cx)
                .room_members_error()
                .unwrap_or_default()
                .to_string()
        })
        .map_err(|err| err.to_string())?;
    same(
        "the reason after reloading the room",
        still_shown.as_str(),
        "그룹을 이끄는 봇이 그사이 바뀌었어요. 다시 저장해 주세요.",
    )?;
    editor.save(&after, &[second])?;
    same(
        "saving again",
        editor.settled("save again").await?,
        (None, String::new()),
    )?;
    same(
        "the group after saving again",
        room.saved(),
        (ids(&[second]), second.to_string()),
    )
}

async fn renaming(editor: &mut Editor<'_>, room: &Room) -> Result<(), String> {
    let [_, second, third] = room.bots.each_ref().map(String::as_str);
    let known = editor.room_with_coordinator(&room.id, second).await?;
    let (status, reply) =
        room.change(json!({"memberBotIds": [third, second], "coordinatorBotId": second}));
    same("another client reorders", status, 200).map_err(|err| format!("{err} {reply}"))?;
    editor.save_named(&known, &[second], "  출시 팀 ")?;
    same(
        "a name only",
        editor.settled("rename").await?,
        (None, String::new()),
    )?;
    same("the new name", room.name().as_str(), "출시 팀")?;
    same(
        "the group after a new name",
        room.saved(),
        (ids(&[third, second]), second.to_string()),
    )?;
    editor.save_named(&known, &[second], "   ")?;
    let (chosen, reason) = editor.settled("empty name").await?;
    same("the list with an empty name", chosen, Some(ids(&[second])))?;
    same("the reason", reason.as_str(), "그룹 이름을 적어 주세요.")?;
    same(
        "the name after an empty name",
        room.name().as_str(),
        "출시 팀",
    )?;
    editor.save_named(&known, &[second, third], "배포 팀")?;
    same(
        "a name and members",
        editor.settled("rename and members").await?,
        (None, String::new()),
    )?;
    same("both names", room.name().as_str(), "배포 팀")?;
    same(
        "both members",
        room.saved(),
        (ids(&[second, third]), second.to_string()),
    )?;
    editor.save_named(&known, &[second, "a-bot-that-is-gone"], "거절될 이름")?;
    let (chosen, reason) = editor.settled("refused name").await?;
    same(
        "the list after a refusal",
        chosen,
        Some(ids(&[second, "a-bot-that-is-gone"])),
    )?;
    same(
        "the reason for the refusal",
        reason.as_str(),
        "고른 봇 가운데 없어진 봇이 있어요. 그 봇을 빼고 다시 저장해 주세요.",
    )?;
    same(
        "the typed name after a refusal",
        editor.typed_name()?,
        Some("거절될 이름".to_string()),
    )?;
    same("the name after a refusal", room.name().as_str(), "배포 팀")
}

async fn run_journey(editor: &mut Editor<'_>, room: &Room) -> Result<(), String> {
    let [first, second, third] = room.bots.each_ref().map(String::as_str);
    let (status, reply) = room.change(json!({"memberBotIds": [second, third]}));
    same(
        "a roster without its coordinator",
        (status, reply["error"]["code"].as_str()),
        (400, Some("room_coordinator_not_member")),
    )?;
    let known = editor.room_with_coordinator(&room.id, first).await?;
    let id = room.id.clone();
    editor
        .app
        .update(editor.cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, cx| pane.select_room(Some(id), cx));
        })
        .map_err(|err| err.to_string())?;
    let outcomes = [
        (
            "the leading bot after a new order",
            reorder(editor, room, &known).await,
        ),
        (
            "removing the first bot of a group",
            remove_first(editor, room, &known).await,
        ),
        (
            "the chosen bots after a refused save",
            refused_save(editor, room, &known).await,
        ),
        ("a new group name", renaming(editor, room).await),
    ];
    let mut lost = 0;
    for (what, outcome) in outcomes {
        match outcome {
            Ok(()) => println!("KEPT {what}"),
            Err(reason) => {
                println!("LOST {what}\n  {reason}");
                lost += 1;
            }
        }
    }
    same("lost", lost, 0)
}

pub fn run() {
    let (journey, address) = Journey::start();
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let base_url = format!("http://{address}");
    let room = Room::create(address);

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
            let handle = cx
                .open_window(
                    WindowOptions {
                        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                            Point::new(px(-20000.0), px(-20000.0)),
                            size(px(1440.0), px(900.0)),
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
                                backend,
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
                .expect("open hidden DeskApp window");
            let app = handle.entity(cx).expect("DeskApp entity");
            cx.spawn(async move |cx: &mut AsyncApp| {
                let mut editor = Editor {
                    cx,
                    window: handle.into(),
                    app: &app,
                };
                let outcome = run_journey(&mut editor, &room).await;
                journey_in_app.cleanup();
                if let Err(err) = outcome {
                    eprintln!("room_members_real_server_journey failed: {err}");
                    std::process::exit(1);
                }
                completed_in_app.store(true, Ordering::SeqCst);
                println!("room_members_real_server_journey: PASSED");
                let _ = cx.update(|cx| cx.quit());
            })
            .detach();
        });

    if !completed.load(Ordering::SeqCst) {
        journey.cleanup();
        eprintln!("the app exited before the room members journey completed");
        std::process::exit(1);
    }
}
