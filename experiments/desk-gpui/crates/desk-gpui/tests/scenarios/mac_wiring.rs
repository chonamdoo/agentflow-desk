use super::read_only_send::{LIMIT, Relay, connect, connected, open};
use super::*;
use crate::backend::BackendMsg;
use crate::bots_pane::{LateActions, LateBlock};
use crate::mac_helper::{Cue, NotifyAccess, RecordedCues};
use crate::settings_pane::SettingsTab;
use crate::theme::ThemeMode;
use desk_protocol::{CreateBotRequest, StartSessionOutcome, StartSessionRequest, WhenBusy};
use gpui::observe::ObservedNode;
use gpui::{
    EntityInputHandler, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    PlatformInput, ScrollDelta, ScrollWheelEvent,
};

const MODEL: &str = "claude-sonnet-4-6";
const CHOICE: &str = "wiring-choice";
const CHECKLIST: &str = "wiring-checklist";
const LONG: &str =
    "아주 긴 한국어 설명이 이어져도 화면 밖으로 나가지 않아야 하는 후속 제안 문장입니다";

fn text(err: impl std::fmt::Display) -> String {
    err.to_string()
}

fn expect(ok: bool, what: impl FnOnce() -> String) -> Result<(), String> {
    ok.then_some(()).ok_or_else(what)
}

#[derive(Clone, Copy, Debug)]
enum Target<'a> {
    Id(&'a str),
    Text(&'a str),
}

struct Screen<'a> {
    win: &'a LiveGpuiWindow,
    relay: &'a Relay,
}

impl Screen<'_> {
    fn nodes(&self, cx: &mut AsyncApp) -> Result<Vec<ObservedNode>, String> {
        self.win
            .handle
            .update(cx, |_, window, cx| {
                window.draw(cx).clear();
                window.observe_begin();
                window.draw(cx).clear();
                window.observe_take()
            })
            .map_err(text)
    }

    fn is(node: &ObservedNode, target: Target<'_>) -> bool {
        match target {
            Target::Id(id) => node.id.as_deref() == Some(id),
            Target::Text(label) => node.text.as_ref().is_some_and(|t| t.text == label),
        }
    }

    fn find(nodes: &[ObservedNode], target: Target<'_>) -> Option<gpui::Point<gpui::Pixels>> {
        nodes.iter().find_map(|node| {
            let shown = node.bounds.intersect(&node.clip);
            (Self::is(node, target) && shown.size.width > px(1.) && shown.size.height > px(1.))
                .then(|| shown.center())
        })
    }

    fn shows(&self, cx: &mut AsyncApp, target: Target<'_>) -> Result<bool, String> {
        Ok(Self::find(&self.nodes(cx)?, target).is_some())
    }

    fn shows_part(&self, cx: &mut AsyncApp, part: &str) -> Result<bool, String> {
        Ok(self.nodes(cx)?.iter().any(|node| {
            node.text.as_ref().is_some_and(|t| t.text.contains(part))
                && node.bounds.intersect(&node.clip).size.height > px(1.)
        }))
    }

    async fn wait(
        &self,
        cx: &mut AsyncApp,
        what: &str,
        mut ready: impl FnMut(&mut AsyncApp) -> Result<bool, String>,
    ) -> Result<(), String> {
        let result = wait_for_condition(cx, LIMIT, what, |cx| {
            self.win
                .handle
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .map_err(text)?;
            ready(cx)
        })
        .await;
        if result.is_err() {
            let seen: Vec<String> = self
                .nodes(cx)?
                .into_iter()
                .filter_map(|node| node.id.or(node.text.map(|t| t.text.to_string())))
                .collect();
            return result.map_err(|e| format!("{e}; screen: {seen:?}"));
        }
        result
    }

    async fn place(
        &self,
        cx: &mut AsyncApp,
        target: Target<'_>,
    ) -> Result<gpui::Point<gpui::Pixels>, String> {
        let mut at = None;
        self.wait(cx, &format!("{target:?} on screen"), |cx| {
            let nodes = self.nodes(cx)?;
            at = Self::find(&nodes, target);
            if at.is_none()
                && let Some(node) = nodes.iter().find(|node| Self::is(node, target))
            {
                let below = node.bounds.center().y > node.clip.center().y;
                self.scroll(cx, node.clip.center(), if below { -160. } else { 160. })?;
            }
            Ok(at.is_some())
        })
        .await?;
        at.ok_or_else(|| format!("no place for {target:?}"))
    }

    async fn click(&self, cx: &mut AsyncApp, target: Target<'_>) -> Result<(), String> {
        let at = self.place(cx, target).await?;
        self.click_at(cx, at)
    }

    fn click_at(
        &self,
        cx: &mut AsyncApp,
        position: gpui::Point<gpui::Pixels>,
    ) -> Result<(), String> {
        let modifiers = Modifiers::default();
        self.win
            .handle
            .update(cx, |_, window, cx| {
                for event in [
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers,
                    }),
                    PlatformInput::MouseDown(MouseDownEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                        first_mouse: false,
                    }),
                    PlatformInput::MouseUp(MouseUpEvent {
                        button: MouseButton::Left,
                        position,
                        modifiers,
                        click_count: 1,
                    }),
                ] {
                    window.observe_dispatch_event(event, cx);
                }
            })
            .map_err(text)
    }

    fn scroll(
        &self,
        cx: &mut AsyncApp,
        position: gpui::Point<gpui::Pixels>,
        by: f32,
    ) -> Result<(), String> {
        self.win
            .handle
            .update(cx, |_, window, cx| {
                window.observe_dispatch_event(
                    PlatformInput::ScrollWheel(ScrollWheelEvent {
                        position,
                        delta: ScrollDelta::Pixels(point(px(0.), px(by))),
                        ..Default::default()
                    }),
                    cx,
                );
            })
            .map_err(text)
    }

    fn press(&self, cx: &mut AsyncApp, keys: &str) -> Result<(), String> {
        self.win
            .handle
            .update(cx, |_, window, cx| {
                window.draw(cx).clear();
                window.dispatch_keystroke(Keystroke::parse(keys).expect("keys"), cx);
            })
            .map_err(text)
    }

    async fn requested(
        &self,
        cx: &mut AsyncApp,
        request: &str,
        times: usize,
    ) -> Result<(), String> {
        self.wait(cx, &format!("{request} x{times}"), |_| {
            Ok(self.relay.requests(request) >= times)
        })
        .await?;
        self.settle(cx).await?;
        let seen = self.relay.requests(request);
        expect(seen == times, || {
            format!("{request} was sent {seen} times, want {times}")
        })
    }

    async fn settle(&self, cx: &mut AsyncApp) -> Result<(), String> {
        cx.background_executor()
            .timer(Duration::from_millis(250))
            .await;
        self.nodes(cx).map(drop)
    }

    fn app<R>(
        &self,
        cx: &mut AsyncApp,
        read: impl FnOnce(&DeskApp, &App) -> R,
    ) -> Result<R, String> {
        self.win.app.read_with(cx, read).map_err(text)
    }

    fn tell(&self, message: BackendMsg) -> Result<(), String> {
        self.win.backend.ui_tx.try_send(message).map_err(text)
    }

    fn capture(&self, cx: &mut AsyncApp, name: &str) -> Result<(), String> {
        let Some(folder) = std::env::var_os("AF_GPUI_CAPTURE_DIR").map(PathBuf::from) else {
            return Ok(());
        };
        std::fs::create_dir_all(&folder).map_err(text)?;
        let original = self.app(cx, |app, _| app.theme_mode)?;
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            self.win
                .app
                .update(cx, |app, cx| app.set_theme_mode(mode, cx))
                .map_err(text)?;
            self.nodes(cx)?;
            let (w, h, mut bytes) = self
                .win
                .handle
                .update(cx, |_, window, _| window.observe_render_image())
                .map_err(text)?
                .ok_or_else(|| format!("{name}: no image"))?;
            for pixel in bytes.chunks_exact_mut(4) {
                pixel.swap(0, 2);
            }
            image::save_buffer(
                folder.join(format!("{name}-{mode:?}.png")),
                &bytes,
                w,
                h,
                image::ColorType::Rgba8,
            )
            .map_err(text)?;
        }
        self.win
            .app
            .update(cx, |app, cx| app.set_theme_mode(original, cx))
            .map_err(text)
    }
}

struct Server<'a> {
    runtime: &'a tokio::runtime::Runtime,
    base_url: &'a str,
    token: &'a str,
    client: DeskClient,
    root: PathBuf,
}

impl Server<'_> {
    fn call(&self, method: &str, path: &str, body: Option<Value>) -> Result<Value, String> {
        let (status, raw) =
            http_json_request(self.base_url, Some(self.token), method, path, body.as_ref())?;
        expect((200..300).contains(&status), || {
            format!("{method} {path}: {status} {raw}")
        })?;
        serde_json::from_str(&raw).map_err(text)
    }

    fn sql(&self, statement: &str) -> Result<String, String> {
        let output = Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(self.root.join("data/agentflow.db"))
            .arg(statement)
            .output()
            .map_err(text)?;
        expect(output.status.success(), || {
            String::from_utf8_lossy(&output.stderr).into_owned()
        })?;
        Ok(String::from_utf8_lossy(&output.stdout).trim().to_owned())
    }

    fn checked(&self, bot: &str) -> Result<bool, String> {
        match self
            .runtime
            .block_on(self.client.get_bot_result_checklist(bot, CHECKLIST))
        {
            Ok(view) => Ok(view.items.iter().any(|i| i.item_id == "lint" && i.checked)),
            Err(DeskError::HttpStatus { status: 404, .. }) => Ok(false),
            Err(err) => Err(text(err)),
        }
    }

    fn session_status(&self, id: &str) -> Result<SessionStatus, String> {
        self.runtime
            .block_on(self.client.get_session_snapshot(id, Some(1)))
            .map(|snap| snap.session.status)
            .map_err(text)
    }
}

fn late_requests(screen: &Screen<'_>, late: &LateActions<'_>) -> [usize; 4] {
    let LateActions {
        bot,
        choice,
        checklist,
        item,
        project,
        material,
    } = late;
    [
        format!("POST /api/bots/{bot}/genui/{choice}/submit"),
        format!("PATCH /api/bots/{bot}/result-checklists/{checklist}/items/{item}"),
        format!("GET /api/projects/{project}/materials/{material}"),
        format!("PATCH /api/bots/{bot} "),
    ]
    .map(|request| screen.relay.requests(&request))
}

async fn late_actions(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    late: &LateActions<'_>,
    blocks: &[LateBlock],
) -> Result<(), String> {
    let mut leaks = Vec::new();
    for blocked in blocks {
        let before = late_requests(screen, late);
        screen
            .win
            .app
            .update(cx, |app, cx| {
                app.bots_pane
                    .update(cx, |pane, cx| pane.late_stored_actions(*blocked, late, cx))
            })
            .map_err(text)?;
        screen.settle(cx).await?;
        let after = late_requests(screen, late);
        if before != after {
            leaks.push(format!("{blocked:?} {before:?} -> {after:?}"));
        }
    }
    expect(leaks.is_empty(), || {
        format!("late actions were sent [choice, checklist, material, mode]: {leaks:?}")
    })
}

async fn late_blocked(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    late: &LateActions<'_>,
) -> Result<(), String> {
    screen
        .wait(cx, "checklist loaded", |cx| {
            screen.shows(cx, Target::Text(crate::result_checklist::NON_TRUTH_NOTE))
        })
        .await?;
    late_actions(
        cx,
        screen,
        late,
        &[
            LateBlock::Offline,
            LateBlock::HostHeld,
            LateBlock::ReadOnly,
            LateBlock::Estop,
            LateBlock::Busy,
            LateBlock::Paused,
            LateBlock::Unsupported,
        ],
    )
    .await
}

async fn stored_choice(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    late: &LateActions<'_>,
) -> Result<(), String> {
    let bot = late.bot;
    let submit = format!("POST /api/bots/{bot}/genui/{CHOICE}/submit");
    screen.click(cx, Target::Text("안 B")).await?;
    screen.capture(cx, "1-stored-choice")?;
    screen.relay.set_cut(true);
    connected(cx, screen.win, false).await?;
    if screen.shows(cx, Target::Text("선택"))? {
        screen.click(cx, Target::Text("선택")).await?;
    }
    screen.settle(cx).await?;
    expect(screen.relay.requests(&submit) == 0, || {
        "an offline choice was sent".to_owned()
    })?;
    screen.relay.set_cut(false);
    connected(cx, screen.win, true).await?;
    screen.click(cx, Target::Text("안 B")).await?;
    screen.click(cx, Target::Text("선택")).await?;
    screen.requested(cx, &submit, 1).await?;
    screen
        .place(
            cx,
            Target::Text(crate::bots_pane::STORED_CHOICE_ANSWERED_NOTICE),
        )
        .await?;
    screen.click(cx, Target::Text("안 A")).await?;
    expect(!screen.shows(cx, Target::Text("선택"))?, || {
        "an answered card still offers the choice".into()
    })?;
    late_actions(cx, screen, late, &[LateBlock::Answered]).await?;
    let stored = server.sql(&format!(
        "SELECT count(*) FROM bot_approvals WHERE bot_id='{bot}'"
    ))?;
    expect(stored == "1", || {
        format!("the choice stored {stored} approvals")
    })
}

fn toggle_position(
    probe: &crate::genui_view::GenUiLayoutProbe,
) -> Option<gpui::Point<gpui::Pixels>> {
    probe
        .lock()
        .expect("genui probe")
        .get(&format!("genui-toggle:{CHECKLIST}:lint"))
        .map(|bounds| bounds.center())
}

async fn result_checklist(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    probe: &crate::genui_view::GenUiLayoutProbe,
    bot: &str,
) -> Result<(), String> {
    let save = format!("PATCH /api/bots/{bot}/result-checklists/{CHECKLIST}/items/lint");
    screen
        .place(cx, Target::Text(crate::result_checklist::NON_TRUTH_NOTE))
        .await?;
    screen.relay.set_cut(true);
    connected(cx, screen.win, false).await?;
    screen
        .place(cx, Target::Text(crate::result_checklist::OFFLINE_NOTICE))
        .await?;
    screen.capture(cx, "2-checklist-offline")?;
    screen.place(cx, Target::Text("린트 통과 확인")).await?;
    screen.click_at(cx, toggle_position(probe).ok_or("no toggle")?)?;
    screen.settle(cx).await?;
    expect(!server.checked(bot)?, || {
        "an offline toggle was stored".into()
    })?;
    screen.relay.set_cut(false);
    connected(cx, screen.win, true).await?;
    screen
        .place(cx, Target::Text(crate::result_checklist::NON_TRUTH_NOTE))
        .await?;
    let before = screen.relay.requests(&save);
    expect(before == 0, || format!("{before} offline saves were sent"))?;
    screen.place(cx, Target::Text("린트 통과 확인")).await?;
    screen.click_at(cx, toggle_position(probe).ok_or("no toggle")?)?;
    screen.requested(cx, &save, 1).await?;
    expect(server.checked(bot)?, || "the toggle was not stored".into())?;
    screen.capture(cx, "2-result-checklist")?;
    screen.press(cx, "cmd-5")?;
    screen
        .wait(cx, "confirm opened", |cx| {
            screen.app(cx, |app, _| app.center_mode == CenterMode::Confirm)
        })
        .await?;
    server.call(
        "PATCH",
        &format!("/api/bots/{bot}/result-checklists/{CHECKLIST}/items/lint"),
        Some(json!({ "checked": false })),
    )?;
    screen.press(cx, "cmd-6")?;
    screen
        .wait(cx, "a change made elsewhere is read on return", |cx| {
            screen.app(cx, |app, cx| {
                app.center_mode == CenterMode::Bots
                    && app.bots_pane.read(cx).saved_check(bot, CHECKLIST, "lint") == Some(false)
            })
        })
        .await
}

async fn execution_mode(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    bot: &str,
) -> Result<(), String> {
    let stored = || {
        server
            .runtime
            .block_on(server.client.list_bots())
            .map_err(text)?
            .into_iter()
            .find(|b| b.bot_id == bot)
            .map(|b| b.execution_mode.unwrap_or_default())
            .ok_or_else(|| "bot is gone".to_owned())
    };
    let button = Target::Id("bots-execution-mode-rewrite_and_execute");
    if !screen.shows(cx, Target::Id("bots-inspector-tab-1"))? {
        screen
            .click(cx, Target::Id("bots-inspector-toggle-btn"))
            .await?;
    }
    screen.click(cx, Target::Id("bots-inspector-tab-1")).await?;
    let place = screen.place(cx, button).await?;
    screen.capture(cx, "5-execution-mode")?;
    screen.relay.set_cut(true);
    connected(cx, screen.win, false).await?;
    screen.click_at(cx, place)?;
    screen.settle(cx).await?;
    screen.relay.set_cut(false);
    connected(cx, screen.win, true).await?;
    screen.settle(cx).await?;
    expect(stored()? != "rewrite_and_execute", || {
        "an offline click changed the execution mode".into()
    })?;
    screen
        .win
        .app
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, cx| {
                let found = pane.bots().iter().find(|b| b.bot_id == bot).cloned();
                if let Some(found) = found {
                    pane.toggle_bot_deep_drill(&found, cx);
                    pane.toggle_bot_deep_drill(&found, cx);
                }
            })
        })
        .map_err(text)?;
    screen.click(cx, button).await?;
    let mut last = String::new();
    screen
        .wait(cx, "execution mode stored", |_| {
            last = stored()?;
            Ok(last == "rewrite_and_execute")
        })
        .await
        .map_err(|e| format!("{e}: {last}"))?;
    screen
        .requested(cx, &format!("PATCH /api/bots/{bot} "), 1)
        .await?;
    screen
        .wait(cx, "execution mode read back", |cx| {
            screen.app(cx, |app, cx| {
                app.bots_pane.read(cx).bots().iter().any(|b| {
                    b.bot_id == bot && b.execution_mode.as_deref() == Some("rewrite_and_execute")
                })
            })
        })
        .await?;
    screen
        .wait(cx, "the saved mode decides the next send", |cx| {
            screen.app(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                pane.bots()
                    .iter()
                    .any(|b| b.bot_id == bot && pane.bot_deep_drill_enabled(b))
            })
        })
        .await
}

async fn material(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    bot: &str,
    project: &str,
) -> Result<(), String> {
    let send = format!("POST /api/bots/{bot}/messages");
    let file = server.root.join("repo/docs/설계-메모.md");
    screen.click(cx, Target::Id("bot-pages")).await?;
    screen.click(cx, Target::Id("mat-attach-0")).await?;
    screen
        .wait(cx, "material banner", |cx| {
            screen.shows(cx, Target::Id("bots-material-unlink"))
        })
        .await?;
    screen.capture(cx, "3-material")?;
    std::fs::write(&file, "# 바뀐 메모\n\n첨부한 뒤에 고친 내용\n").map_err(text)?;
    let draft = screen.app(cx, |app, cx| {
        app.bots_pane.read(cx).composer.text().to_owned()
    })?;
    expect(!draft.trim().is_empty(), || "no default prompt".into())?;
    screen.press(cx, "enter")?;
    screen.requested(cx, &send, 1).await?;
    screen
        .wait(cx, "changed material refused", |cx| {
            Ok(screen.shows(cx, Target::Id("bots-material-refresh"))?
                && screen.app(cx, |app, cx| {
                    app.bots_pane.read(cx).composer.text() == draft
                })?)
        })
        .await?;
    screen.capture(cx, "3-material-error")?;
    let turns = || server.sql("SELECT count(*) FROM bot_chat_messages WHERE role='user'");
    expect(turns()? == "0", || "the refused material was stored".into())?;
    let listed = server.call("GET", &format!("/api/projects/{project}/materials"), None)?;
    let id = listed["items"][0]["materialId"]
        .as_str()
        .ok_or_else(|| format!("no material id in {listed}"))?;
    screen
        .win
        .app
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, cx| {
                pane.check_material_link(bot, project.to_owned(), id.to_owned(), cx);
                pane.trigger_submit(cx);
            })
        })
        .map_err(text)?;
    screen.capture(cx, "3-material-loading")?;
    screen.requested(cx, &send, 1).await?;
    screen
        .click(cx, Target::Id("bots-material-refresh"))
        .await?;
    screen.settle(cx).await?;
    screen.press(cx, "enter")?;
    screen.requested(cx, &send, 2).await?;
    screen
        .wait(cx, "material sent", |cx| {
            Ok(!screen.shows(cx, Target::Id("bots-material-unlink"))?
                && screen.app(cx, |app, cx| {
                    app.bots_pane.read(cx).composer.text().is_empty()
                })?)
        })
        .await?;
    expect(turns()? == "1", || {
        format!("{:?} user messages were stored", turns())
    })
}

async fn connections(cx: &mut AsyncApp, screen: &Screen<'_>) -> Result<(), String> {
    screen.click(cx, Target::Id("bots-inspector-tab-0")).await?;
    screen
        .click(cx, Target::Id("bots-open-mcp-marketplace"))
        .await?;
    screen
        .wait(cx, "connections screen", |cx| {
            screen.app(cx, |app, _| app.center_mode == CenterMode::Connections)
        })
        .await?;
    screen.capture(cx, "6-connections")
}

async fn fresh_pm(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    project: &str,
) -> Result<(), String> {
    let start = format!("POST /api/orchestration/projects/{project}/pm/start-fresh");
    let button = Target::Id("project-pm-start-fresh-btn");
    let submit = Target::Id("delete-confirm-submit");
    let pm = server.call(
        "POST",
        "/api/sessions",
        Some(json!({
            "projectId": project, "role": "pm", "provider": "claude", "model": MODEL,
            "purpose": "wiring pm", "title": "배선 PM"
        })),
    )?;
    let old = pm["sessionId"]
        .as_str()
        .or_else(|| pm["session"]["id"].as_str())
        .ok_or("no pm session id")?
        .to_owned();
    screen
        .wait(cx, "pm session listed", |cx| {
            screen.app(cx, |app, _| app.sessions_meta.contains_key(&old))
        })
        .await?;
    screen.tell(BackendMsg::SelectSession(old.clone()))?;
    screen
        .wait(cx, "pm header button", |cx| screen.shows(cx, button))
        .await?;
    server
        .runtime
        .block_on(
            server
                .client
                .send_session_message(&old, "[c03-slow-891]", WhenBusy::Queue),
        )
        .map_err(text)?;
    screen
        .wait(cx, "pm is running", |cx| {
            screen.app(cx, |app, _| {
                app.sessions_meta
                    .get(&old)
                    .is_some_and(|meta| meta.status == "running")
            })
        })
        .await?;
    screen.click(cx, button).await?;
    screen.settle(cx).await?;
    expect(!screen.shows(cx, submit)?, || {
        "a running PM offered a fresh start".into()
    })?;
    expect(
        server.session_status(&old)? == SessionStatus::Running,
        || "the running PM turn was stopped".into(),
    )?;
    server
        .runtime
        .block_on(server.client.interrupt_session(&old))
        .map_err(text)?;
    screen
        .wait(cx, "pm is idle", |cx| {
            screen.app(cx, |app, cx| {
                app.pm_fresh_blocked_reason(&old, cx).is_none()
            })
        })
        .await?;
    screen.click(cx, button).await?;
    screen
        .wait(cx, "fresh pm confirm", |cx| screen.shows(cx, submit))
        .await?;
    screen.capture(cx, "4-fresh-pm")?;
    expect(screen.relay.requests(&start) == 0, || {
        "the PM restarted before the confirm".into()
    })?;
    screen.click(cx, submit).await?;
    screen.requested(cx, &start, 1).await?;
    screen
        .wait(cx, "fresh pm opened", |cx| {
            screen.app(cx, |app, _| {
                app.active_session_id.as_deref().is_some_and(|id| id != old)
            })
        })
        .await?;
    screen.capture(cx, "4-fresh-pm-empty")?;
    let archived = server
        .runtime
        .block_on(server.client.get_session_snapshot(&old, Some(1)))
        .map_err(text)?
        .session
        .archived_at;
    expect(archived.is_some(), || "the old PM is not archived".into())?;
    screen.click(cx, Target::Id("project-archive")).await?;
    screen.click(cx, Target::Id("directory-row-0")).await?;
    screen
        .wait(cx, "archived pm opened", |cx| {
            screen.app(cx, |app, cx| {
                app.active_session_id.as_deref() == Some(old.as_str())
                    && app.sessions_meta.contains_key(&old)
                    && app.thread_pane.read(cx).is_session_archived()
            })
        })
        .await?;
    screen.settle(cx).await?;
    screen.capture(cx, "4-archived-pm")?;
    expect(!screen.shows(cx, button)?, || {
        "an archived PM offers a fresh start that would archive the current PM".into()
    })
}

async fn store_request(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    [id, kind, title]: [&str; 3],
    session: &str,
) -> Result<(), String> {
    server.sql(&format!(
        "INSERT INTO inbox_items (id,kind,status,notify,title,body,session_id,created_at,updated_at) \
         SELECT '{id}','{kind}','open','needs_you','{title}','요청 본문',id,created_at,updated_at \
         FROM sessions WHERE id='{session}'"
    ))?;
    screen.relay.set_cut(true);
    connected(cx, screen.win, false).await?;
    screen.relay.set_cut(false);
    connected(cx, screen.win, true).await?;
    screen
        .wait(cx, &format!("{id} in the inbox"), |cx| {
            screen.app(cx, |app, cx| {
                app.inbox_pane
                    .read(cx)
                    .open_items
                    .iter()
                    .any(|item| item.id == id)
            })
        })
        .await
}

async fn settings_tab(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    tab: SettingsTab,
) -> Result<(), String> {
    screen
        .win
        .app
        .update(cx, |app, cx| app.navigate_to_settings(Some(tab), cx))
        .map_err(text)?;
    screen.settle(cx).await
}

async fn click_setting(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    id: &str,
    stored: impl Fn(&desk_protocol::SettingsDocument) -> bool,
) -> Result<(), String> {
    screen.click(cx, Target::Id(id)).await?;
    screen
        .wait(cx, &format!("{id} stored"), |_| {
            server
                .runtime
                .block_on(server.client.get_settings_document())
                .map(|doc| stored(&doc))
                .map_err(text)
        })
        .await
}

async fn notifications(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    cues: &RecordedCues,
    session: &str,
) -> Result<(), String> {
    settings_tab(cx, screen, SettingsTab::Media).await?;
    click_setting(cx, screen, server, "settings-notif-browser", |doc| {
        doc.notifications.browser
    })
    .await?;
    screen
        .wait(cx, "refused notification access", |cx| {
            screen.shows_part(cx, "macOS가 알림을 막고 있습니다")
        })
        .await?;
    screen.capture(cx, "7-notifications")?;
    expect(cues.take().contains(&Cue::AskedNotifyAccess), || {
        "the system permission was not asked".into()
    })?;

    let approval = |id| [id, "approval", "배포를 승인해 주세요"];
    store_request(cx, screen, server, approval("ask-1"), session).await?;
    screen
        .wait(cx, "attention toast", |cx| {
            screen.shows(cx, Target::Id("attention-open-attention:ask-1"))
        })
        .await?;
    screen.capture(cx, "7-toast")?;
    let heard = cues.take();
    let count = |wanted: fn(&Cue) -> bool| heard.iter().filter(|cue| wanted(cue)).count();
    expect(
        count(|c| *c == Cue::Chime) == 1 && count(|c| matches!(c, Cue::Notify(_))) == 1,
        || format!("one approval gave {heard:?}"),
    )?;
    screen
        .click(cx, Target::Id("attention-open-attention:ask-1"))
        .await?;
    screen
        .wait(cx, "toast opened the session", |cx| {
            screen.app(cx, |app, _| {
                app.active_session_id.as_deref() == Some(session)
            })
        })
        .await?;

    let asked = "어느 방식으로 배포할까요?";
    let question = ["ask-3", "question", asked];
    store_request(cx, screen, server, question, session).await?;
    let toast = Target::Id("attention-open-attention:ask-3");
    screen
        .wait(cx, "question toast", |cx| screen.shows(cx, toast))
        .await?;
    let notified: Vec<_> = cues
        .take()
        .into_iter()
        .filter_map(|cue| match cue {
            Cue::Notify(notice) => Some(notice.body),
            _ => None,
        })
        .collect();
    settings_tab(cx, screen, SettingsTab::Media).await?;
    screen.click(cx, toast).await?;
    screen
        .wait(cx, "the toast opened the conversation", |cx| {
            screen.app(cx, |app, _| {
                app.center_mode != CenterMode::Settings
                    && app.active_session_id.as_deref() == Some(session)
            })
        })
        .await?;
    server.sql("DELETE FROM inbox_items WHERE id='ask-3'")?;
    expect(notified == [asked], || {
        format!("a question notification said {notified:?}")
    })?;

    settings_tab(cx, screen, SettingsTab::Media).await?;
    click_setting(cx, screen, server, "settings-notif-toasts", |doc| {
        !doc.notifications.toasts
    })
    .await?;
    click_setting(cx, screen, server, "settings-notif-browser", |doc| {
        !doc.notifications.browser
    })
    .await?;
    click_setting(cx, screen, server, "settings-notif-sound", |doc| {
        !doc.notifications.sound
    })
    .await?;
    cx.background_executor()
        .timer(Duration::from_millis(3_100))
        .await;
    cues.take();
    store_request(cx, screen, server, approval("ask-2"), session).await?;
    screen.settle(cx).await?;
    let heard = cues.take();
    expect(heard.is_empty(), || {
        format!("switched-off alerts still gave {heard:?}")
    })?;
    expect(
        !screen.shows(cx, Target::Id("attention-open-attention:ask-2"))?,
        || "a switched-off toast was shown".into(),
    )
}

async fn read_aloud(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    cues: &RecordedCues,
    session: &str,
) -> Result<(), String> {
    let spoken = || {
        let heard = cues.take();
        heard
            .into_iter()
            .filter_map(|cue| match cue {
                Cue::Speak(words) => Some(words),
                _ => None,
            })
            .collect::<Vec<_>>()
    };
    let turn = async |cx: &mut AsyncApp, prompt: &str| {
        let before = server.sql("SELECT count(*) FROM turns WHERE status='completed'")?;
        server
            .runtime
            .block_on(
                server
                    .client
                    .send_session_message(session, prompt, WhenBusy::Queue),
            )
            .map_err(text)?;
        screen
            .wait(cx, "turn finished", |cx| {
                Ok(
                    server.sql("SELECT count(*) FROM turns WHERE status='completed'")? != before
                        && screen.app(cx, |app, _| {
                            app.sessions_meta
                                .get(session)
                                .is_some_and(|meta| meta.status == "idle")
                        })?,
                )
            })
            .await?;
        cx.background_executor()
            .timer(Duration::from_millis(700))
            .await;
        Ok::<(), String>(())
    };
    turn(cx, "조용한 첫 질문").await?;
    let quiet = spoken();
    expect(quiet.is_empty(), || {
        format!("read-aloud is off but said {quiet:?}")
    })?;
    settings_tab(cx, screen, SettingsTab::Media).await?;
    click_setting(cx, screen, server, "settings-voice-ra-enabled", |doc| {
        doc.voice.read_aloud.enabled
    })
    .await?;
    let voice_pos = screen
        .place(cx, Target::Id("settings-voice-ra-enabled"))
        .await?;
    screen.scroll(cx, voice_pos, -140.)?;
    screen.settle(cx).await?;
    screen.capture(cx, "7-voice")?;
    turn(cx, "읽어 줄 질문").await?;
    let words = spoken();
    expect(
        words.len() == 1 && words[0].ends_with("claude-ok-891") && words[0].contains(": "),
        || format!("one finished turn said {words:?}"),
    )?;
    click_setting(cx, screen, server, "settings-voice-ra-enabled", |doc| {
        !doc.voice.read_aloud.enabled
    })
    .await?;
    screen
        .wait(cx, "speech stopped", |_| {
            Ok(cues.take().contains(&Cue::StopSpeaking))
        })
        .await
}

async fn followups(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    session: &str,
) -> Result<(), String> {
    let send = format!("POST /api/sessions/{session}/messages");
    let (short, long) = ("시험을 더 써 줘", LONG.repeat(3));
    let seed = |id: &str| {
        let item = json!({
            "id": id, "kind": "followups", "status": "completed", "source": "agent",
            "suggestions": [{ "prompt": short, "label": "시험 추가" }, { "prompt": long }]
        });
        server.sql(&format!(
            "INSERT INTO items (session_id,id,thread_id,turn_id,position,kind,status,data,created_at,updated_at) \
             SELECT session_id,'{id}',thread_id,id,9999,'followups','completed','{item}',started_at,started_at \
             FROM turns WHERE session_id='{session}' ORDER BY started_at DESC LIMIT 1"
        ))
    };
    seed("follow-1")?;
    screen.tell(BackendMsg::SelectSession(session.to_owned()))?;
    let chip = Target::Id("thread-followup-0");
    screen
        .wait(cx, "follow-up chips", |cx| screen.shows(cx, chip))
        .await?;
    screen.capture(cx, "7-followups")?;
    expect(
        !screen.shows(cx, Target::Text(&long))? && screen.shows_part(cx, "…")?,
        || "the long chip is not shortened".into(),
    )?;
    let composer = |cx: &mut AsyncApp| {
        screen.app(cx, |app, cx| {
            app.thread_pane.read(cx).composer.text().to_owned()
        })
    };
    screen.click(cx, chip).await?;
    screen.settle(cx).await?;
    expect(composer(cx)? == short, || {
        "the chip did not fill the composer".into()
    })?;
    expect(screen.relay.requests(&send) == 0, || {
        "a fill-only chip sent a message".into()
    })?;
    screen
        .win
        .app
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, _| pane.composer.clear())
        })
        .map_err(text)?;

    settings_tab(cx, screen, SettingsTab::General).await?;
    expect(screen.shows(cx, Target::Text("웹 화면 언어"))?, || {
        "the language row is not named after the web screen".into()
    })?;
    screen.capture(cx, "8-language")?;
    click_setting(cx, screen, server, "settings-followups-send", |doc| {
        doc.followups.send_on_click
    })
    .await?;
    screen.tell(BackendMsg::SelectSession(session.to_owned()))?;
    screen
        .wait(cx, "follow-up chips again", |cx| screen.shows(cx, chip))
        .await?;
    screen
        .win
        .app
        .update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| {
                pane.set_model_picker_state(
                    crate::thread_pane::PickerScope::Session(session.to_owned()),
                    None,
                    Some(crate::model_picker::ModelSelection {
                        provider: "claude".into(),
                        model: Some(MODEL.into()),
                        effort: None,
                    }),
                    false,
                    cx,
                )
            })
        })
        .map_err(text)?;
    screen.click(cx, chip).await?;
    screen
        .wait(cx, "reason without a model", |cx| {
            screen.shows_part(cx, "지금은 보낼 수 없습니다")
        })
        .await?;
    screen.capture(cx, "7-followups-error")?;
    expect(screen.shows(cx, Target::Id("thread-send-btn"))?, || {
        "follow-up chips pushed the composer off screen".into()
    })?;
    expect(screen.relay.requests(&send) == 0, || {
        "a chip without a model sent a message".into()
    })?;
    screen.tell(BackendMsg::SelectSession(session.to_owned()))?;
    screen
        .wait(cx, "model available again", |cx| {
            screen.app(cx, |app, cx| app.thread_pane.read(cx).can_send())
        })
        .await?;

    screen.relay.set_cut(true);
    connected(cx, screen.win, false).await?;
    screen.click(cx, chip).await?;
    let offline = crate::project_home_confirm::PreSendReadiness::BlockedOffline.notice_message();
    let refused = screen
        .wait(cx, "offline refusal", |cx| {
            screen.app(cx, |app, cx| {
                app.action_notice.as_ref().map(|(words, _)| words.as_str()) == offline
                    && app.thread_pane.read(cx).composer.text() == short
            })
        })
        .await;
    if let Err(err) = refused {
        let state = screen.app(cx, |app, cx| {
            let pane = app.thread_pane.read(cx);
            format!(
                "notice {:?}, error {:?}, composer {:?}, sending {}, can send {}",
                app.action_notice,
                pane.error_message,
                pane.composer.text(),
                pane.sending(),
                pane.can_send()
            )
        })?;
        return Err(format!("{state}; {err}"));
    }
    screen.relay.set_cut(false);
    connected(cx, screen.win, true).await?;
    screen.settle(cx).await?;
    let stored = || {
        server.sql(&format!(
            "SELECT count(*) FROM items WHERE session_id='{session}' AND kind='user_message' AND data LIKE '%{short}%'"
        ))
    };
    expect(
        screen.relay.requests(&send) == 0 && stored()? == "0",
        || "an offline chip was delivered".into(),
    )?;
    screen
        .wait(cx, "chips after reconnect", |cx| screen.shows(cx, chip))
        .await?;
    screen.click(cx, chip).await?;
    screen.requested(cx, &send, 1).await?;
    screen
        .wait(cx, "follow-up stored", |_| Ok(stored()? == "1"))
        .await
}

async fn readonly_state(
    cx: &mut AsyncApp,
    screen: &Screen<'_>,
    server: &Server<'_>,
    probe: &crate::genui_view::GenUiLayoutProbe,
    (bot, unopened): (&str, &str),
    project: &str,
) -> Result<(), String> {
    let ro_token = provision_mobile_token_named(
        server.base_url,
        server.token,
        "mobile:readonly",
        "GPUI-2561-RO",
    )?;
    let ro_client = DeskConfig::new(server.base_url, &ro_token)
        .and_then(DeskClient::new)
        .map_err(text)?;
    let pm_err = server
        .runtime
        .block_on(ro_client.start_fresh_project_pm(project, "pm-ro-check"))
        .err()
        .ok_or_else(|| "read-only token was allowed to start fresh PM".to_owned())?;
    expect(pm_err.is_forbidden(), || {
        format!("read-only PM refusal was not 403: {pm_err}")
    })?;

    connect(screen.win, &screen.relay.url, &ro_token)?;
    connected(cx, screen.win, true).await?;
    open(cx, screen.win, BackendMsg::SelectBot(bot.to_owned())).await?;
    if screen.shows(cx, Target::Id("bots-inspector-close-btn"))? {
        screen
            .click(cx, Target::Id("bots-inspector-close-btn"))
            .await?;
    }
    screen
        .wait(cx, "readonly checklist loaded", |cx| {
            let nodes = screen.nodes(cx)?;
            if Screen::find(
                &nodes,
                Target::Text(crate::result_checklist::NON_TRUTH_NOTE),
            )
            .is_some()
            {
                return Ok(true);
            }
            if let Some(scroll_at) = Screen::find(&nodes, Target::Id("bots-runs-scroll")) {
                screen.scroll(cx, scroll_at, 320.)?;
            }
            Ok(false)
        })
        .await?;
    screen.place(cx, Target::Text("린트 통과 확인")).await?;
    screen.click_at(cx, toggle_position(probe).ok_or("no toggle")?)?;
    screen
        .place(cx, Target::Text(crate::result_checklist::READ_ONLY_NOTICE))
        .await?;
    screen.capture(cx, "9-readonly-checklist")?;
    if !screen.shows(cx, Target::Id("bots-inspector-tab-1"))? {
        screen
            .click(cx, Target::Id("bots-inspector-toggle-btn"))
            .await?;
    }
    screen.click(cx, Target::Id("bots-inspector-tab-1")).await?;
    screen
        .win
        .handle
        .update(cx, |_, window, cx| {
            screen.win.app.update(cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    pane.focus_handle.focus(window);
                    pane.replace_text_in_range(None, "권한 확인", window, cx);
                });
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
        })
        .map_err(text)?;
    screen
        .wait(cx, "readonly composer lock", |cx| {
            screen.app(cx, |app, cx| {
                app.bots_pane.read(cx).read_only_send_reason().is_some()
            })
        })
        .await?;
    screen.capture(cx, "9-readonly")?;
    screen
        .click(cx, Target::Id("bots-inspector-close-btn"))
        .await?;
    let load = format!("GET /api/bots/{unopened}/result-checklists/{CHECKLIST}");
    screen.tell(BackendMsg::SelectBot(unopened.to_owned()))?;
    screen
        .wait(
            cx,
            "a locked device still reads the saved checklist",
            |cx| {
                Ok(screen.relay.requests(&load) > 0
                    && screen.app(cx, |app, cx| {
                        app.bots_pane
                            .read(cx)
                            .saved_check(unopened, CHECKLIST, "lint")
                            == Some(true)
                    })?)
            },
        )
        .await?;
    screen
        .place(cx, Target::Text(crate::result_checklist::READ_ONLY_NOTICE))
        .await?;
    screen.capture(cx, "9-readonly-saved-checklist")
}

pub(super) async fn run(
    cx: &mut AsyncApp,
    server: Arc<Mutex<Option<IsolatedRealServer>>>,
    runtime: Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let (base_url, token, root) = {
        let guard = server.lock().expect("server lock");
        let srv = guard.as_ref().ok_or("missing server")?;
        (
            srv.base_url.clone(),
            srv.token.clone(),
            srv.root_path().to_path_buf(),
        )
    };
    let client = |url: &str| {
        DeskConfig::new(url, &token)
            .and_then(DeskClient::new)
            .map_err(text)
    };
    let server = Server {
        runtime: &runtime,
        base_url: &base_url,
        token: &token,
        client: client(&base_url)?,
        root: root.clone(),
    };
    server.call(
        "PATCH",
        "/api/settings",
        Some(json!({ "models": { "custom": { "claude": [{ "id": MODEL }] } } })),
    )?;
    let repo = root.join("repo");
    std::fs::create_dir_all(repo.join("docs")).map_err(text)?;
    std::fs::write(repo.join("docs/설계-메모.md"), "# 설계 메모\n\n첫 내용\n").map_err(text)?;
    let project = server.call(
        "POST",
        "/api/projects",
        Some(json!({ "name": "배선 확인", "path": repo.display().to_string() })),
    )?["project"]["id"]
        .as_str()
        .ok_or("no project id")?
        .to_owned();
    let create_bot = |slug: &str, name: &str| {
        let bot = runtime
            .block_on(server.client.create_bot(&CreateBotRequest {
                slug: slug.to_owned(),
                display_name: name.to_owned(),
                kind: "worker".to_owned(),
                role: "engineer".to_owned(),
                autonomy_level: 1,
                write_mode: Some("read_only".to_owned()),
                ..Default::default()
            }))
            .map_err(text)?
            .bot_id;
        server.call(
            "POST",
            &format!("/api/bots/{bot}/genui"),
            Some(json!({
                "blockId": CHECKLIST, "kind": "toggle_group", "title": "결과 확인",
                "toggles": [
                    { "id": "lint", "label": "린트 통과 확인", "enabled": false },
                    { "id": "docs", "label": LONG, "enabled": false }
                ]
            })),
        )?;
        Ok::<_, String>(bot)
    };
    let bot = create_bot("wiring-bot", "배선 봇")?;
    let unopened = create_bot("wiring-bot-2", "처음 여는 봇")?;
    server.call(
        "PATCH",
        &format!("/api/bots/{unopened}/result-checklists/{CHECKLIST}/items/lint"),
        Some(json!({ "checked": true })),
    )?;
    let genui = format!("/api/bots/{bot}/genui");
    server.call(
        "POST",
        &genui,
        Some(json!({
            "blockId": CHOICE, "kind": "choice_list", "title": "배포 방법",
            "content": { "options": [{ "id": "a", "title": "안 A" }, { "id": "b", "title": "안 B" }] }
        })),
    )?;

    let relay = Relay::start(&base_url)?;
    let first = client(&relay.url)?;
    let home = root.join("gpui-client-home");
    let (width, height) = if std::env::var_os("AF_GPUI_NARROW").is_some() {
        (900.0, 640.0)
    } else {
        (1440.0, 1000.0)
    };
    let win = cx
        .update(|cx| LiveGpuiWindow::open(cx, &runtime, first, &home, width, height))
        .map_err(text)??;
    let cues = RecordedCues::new(NotifyAccess::Denied);
    let probe = crate::genui_view::GenUiLayoutProbe::default();
    win.app
        .update(cx, |app, cx| {
            app.cues = cues.clone();
            app.bots_pane
                .update(cx, |pane, _| pane.genui_layout_probe = Some(probe.clone()));
        })
        .map_err(text)?;
    let screen = Screen {
        win: &win,
        relay: &relay,
    };
    connect(&win, &relay.url, &token)?;
    connected(cx, &win, true).await?;
    screen.tell(BackendMsg::SelectProject(project.clone()))?;
    screen
        .wait(cx, "project selected", |cx| {
            screen.app(cx, |app, _| {
                app.active_project_id.as_deref() == Some(project.as_str())
            })
        })
        .await?;

    open(cx, &win, BackendMsg::SelectBot(bot.clone())).await?;
    let late = LateActions {
        bot: &bot,
        choice: CHOICE,
        checklist: CHECKLIST,
        item: "lint",
        project: &project,
        material: "late-material",
    };
    let mut failed = Vec::new();
    let mut note = |step: &str, result: Result<(), String>| match result {
        Ok(()) => println!("PASS {step}"),
        Err(err) => {
            println!("FAIL {step}: {err}");
            failed.push(format!("{step}: {err}"));
        }
    };
    note("late actions", late_blocked(cx, &screen, &late).await);
    note(
        "stored choice",
        stored_choice(cx, &screen, &server, &late).await,
    );
    note(
        "result checklist",
        result_checklist(cx, &screen, &server, &probe, &bot).await,
    );
    note(
        "execution mode",
        execution_mode(cx, &screen, &server, &bot).await,
    );
    note(
        "project material",
        material(cx, &screen, &server, &bot, &project).await,
    );

    note("connections", connections(cx, &screen).await);

    note("fresh PM", fresh_pm(cx, &screen, &server, &project).await);

    let outcome = runtime
        .block_on(server.client.start_session(&StartSessionRequest {
            project_id: Some(project.clone()),
            provider: Some("claude".into()),
            model: Some(MODEL.into()),
            title: Some("읽어주기 확인".into()),
            create_worktree: Some(false),
            ..Default::default()
        }))
        .map_err(text)?;
    let StartSessionOutcome::Started { session_id, .. } = outcome else {
        return Err(format!("no session: {outcome:?}"));
    };
    screen
        .wait(cx, "session listed", |cx| {
            screen.app(cx, |app, _| app.sessions_meta.contains_key(&session_id))
        })
        .await?;
    cues.take();
    note(
        "read aloud",
        read_aloud(cx, &screen, &server, &cues, &session_id).await,
    );
    note(
        "notifications",
        notifications(cx, &screen, &server, &cues, &session_id).await,
    );
    note(
        "follow-ups and web language",
        followups(cx, &screen, &server, &session_id).await,
    );
    note(
        "read-only refusal",
        readonly_state(cx, &screen, &server, &probe, (&bot, &unopened), &project).await,
    );

    win.shutdown(cx);
    expect(failed.is_empty(), || failed.join("\n"))?;
    println!("GPUI_2561_MAC_WIRING_PASS");
    Ok(())
}
