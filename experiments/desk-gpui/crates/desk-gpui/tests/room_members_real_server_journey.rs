use std::os::unix::fs::PermissionsExt;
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
use crate::scenarios::session_question_answer_real_server_journey::{
    HOST_TOKEN, Journey, draw_window, http_json, make_temp_dir, seed_settings,
    start_isolated_server, wait_for,
};
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

const WAIT: Duration = Duration::from_secs(20);

fn ok(base_url: &str, method: &str, path: &str, body: Value) -> Value {
    let (status, reply) = http_json(base_url, method, path, HOST_TOKEN, Some(&body));
    assert!(
        matches!(status, 200 | 201),
        "{method} {path}: {status} {reply}"
    );
    reply
}

struct Room {
    base_url: String,
    id: String,
    bots: [String; 3],
}

impl Room {
    fn create(base_url: String) -> Self {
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
            let reply = ok(&base_url, "POST", "/api/bots", body);
            let bot = reply.get("bot").unwrap_or(&reply);
            bot["botId"].as_str().expect("botId").to_string()
        });
        let body = json!({
            "name": "봄밤 모임", "mode": "pipeline",
            "coordinatorBotId": bots[0], "memberBotIds": bots,
        });
        let reply = ok(&base_url, "POST", "/api/rooms", body);
        let room = reply.get("room").unwrap_or(&reply);
        let id = room["roomId"].as_str().expect("roomId").to_string();
        Self { base_url, id, bots }
    }

    fn change(&self, body: Value) -> (u16, Value) {
        http_json(
            &self.base_url,
            "PATCH",
            &format!("/api/rooms/{}", self.id),
            HOST_TOKEN,
            Some(&body),
        )
    }

    fn saved(&self) -> (Vec<String>, String) {
        let (status, reply) = http_json(
            &self.base_url,
            "GET",
            &format!("/api/rooms/{}", self.id),
            HOST_TOKEN,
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
                    pane.choose_room_members(room, members);
                    pane.save_room_members(room, cx);
                });
            })
            .map_err(|err| err.to_string())?;
        draw_window(self.window, self.cx)
    }

    async fn settled(&mut self, label: &str) -> Result<(Option<Vec<String>>, String), String> {
        let app = self.app.clone();
        let mut end = (None, String::new());
        wait_for(self.cx, label, WAIT, |cx| {
            app.read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let chosen = pane.chosen_room_members().map(<[String]>::to_vec);
                let error = pane.error_message().unwrap_or_default().to_string();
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

async fn run_journey(editor: &mut Editor<'_>, room: &Room) -> Result<(), String> {
    let [first, second, third] = room.bots.each_ref().map(String::as_str);
    let ids = |members: &[&str]| members.iter().map(ToString::to_string).collect::<Vec<_>>();

    let (status, reply) = room.change(json!({"memberBotIds": [second, third]}));
    same(
        "a roster without its coordinator",
        (status, reply["error"]["code"].as_str()),
        (400, Some("room_coordinator_not_member")),
    )?;
    println!("room_members: server refuses a roster without its coordinator PASSED");

    let known = editor.room_with_coordinator(&room.id, first).await?;
    let id = room.id.clone();
    editor
        .app
        .update(editor.cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, cx| pane.select_room(Some(id), cx));
        })
        .map_err(|err| err.to_string())?;
    editor.save(&known, &[third, first, second])?;
    same(
        "reorder",
        editor.settled("reorder").await?,
        (None, String::new()),
    )?;
    same(
        "reorder keeps the coordinator",
        room.saved(),
        (ids(&[third, first, second]), first.to_string()),
    )?;
    println!("room_members: reorder keeps the coordinator PASSED");

    editor.save(&known, &[second, third])?;
    same(
        "remove the first bot",
        editor.settled("remove the first bot").await?,
        (None, String::new()),
    )?;
    same(
        "the next bot leads",
        room.saved(),
        (ids(&[second, third]), second.to_string()),
    )?;
    println!("room_members: removing the first bot PASSED");

    let before = editor.room_with_coordinator(&room.id, second).await?;
    let (status, reply) = room.change(json!({"coordinatorBotId": third}));
    same("another client moves the lead", status, 200).map_err(|err| format!("{err} {reply}"))?;
    editor.save(&before, &[second])?;
    let (chosen, reason) = editor.settled("refused save").await?;
    same("the chosen list stays", chosen, Some(ids(&[second])))?;
    same(
        "the reason",
        reason.as_str(),
        "그룹을 이끄는 봇이 그사이 바뀌었어요. 다시 저장해 주세요.",
    )?;
    same(
        "nothing was saved",
        room.saved(),
        (ids(&[second, third]), third.to_string()),
    )?;
    let after = editor.room_with_coordinator(&room.id, third).await?;
    editor.save(&after, &[second])?;
    same(
        "save again",
        editor.settled("save again").await?,
        (None, String::new()),
    )?;
    same(
        "the second save",
        room.saved(),
        (ids(&[second]), second.to_string()),
    )?;
    println!("room_members: refused save keeps the list and can be saved again PASSED");
    Ok(())
}

pub fn run() {
    let journey = Arc::new(Journey {
        root: make_temp_dir("af-room-members-journey"),
        server: Mutex::new(None),
    });
    let panic_journey = Arc::clone(&journey);
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        default_hook(info);
        panic_journey.cleanup();
        std::process::exit(1);
    }));

    let claude = journey.root.join("bin/claude");
    std::fs::create_dir_all(journey.root.join("bin")).expect("mkdir bin");
    std::fs::write(&claude, "#!/bin/sh\necho '2.1.300 (Claude Code)'\n").expect("write claude");
    std::fs::set_permissions(&claude, std::fs::Permissions::from_mode(0o755))
        .expect("chmod claude");
    seed_settings(&journey.root.join("data"), &claude);
    let base_url = start_isolated_server(&journey, HOST_TOKEN);
    let room = Room::create(base_url.clone());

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
