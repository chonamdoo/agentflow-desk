use super::read_only_send::{Relay, connect};
use super::*;
use crate::backend::BackendMsg;
use crate::bots_pane::LayoutProbe;

const LIMIT: Duration = Duration::from_secs(20);
const CARD: &str = "thread-moved-chat";
const DRAFT: &str = "남겨 둘 초안";
const PROVIDERS: [(&str, &str); 3] = [
    ("claude", "claude-sonnet-4-6"),
    ("codex", "gpt-5.4"),
    ("agy", "gemini-4-neon"),
];

struct Desk {
    win: LiveGpuiWindow,
    probe: LayoutProbe,
    relay: Relay,
    owner: DeskClient,
    runtime: Arc<tokio::runtime::Runtime>,
}

impl Desk {
    fn tell(&self, message: BackendMsg) -> Result<(), String> {
        self.win
            .backend
            .ui_tx
            .try_send(message)
            .map_err(|e| e.to_string())
    }

    fn draw(&self, cx: &mut AsyncApp) -> Result<bool, String> {
        self.probe.lock().expect("probe").clear();
        self.win
            .handle
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .map_err(|e| e.to_string())?;
        Ok(self.probe.lock().expect("probe").contains_key(CARD))
    }

    async fn ready(&self, cx: &mut AsyncApp, chat: &str, card: bool) -> Result<(), String> {
        let mut seen = String::new();
        wait_for_condition(cx, LIMIT, "chat ready", |cx| {
            let drawn = self.draw(cx)?;
            self.win
                .app
                .read_with(cx, |app, cx| {
                    let pane = app.thread_pane.read(cx);
                    seen = format!(
                        "active={:?} shown={:?} status={} card={drawn} moved={:?} can_send={} waits={} mode={:?} error={:?}",
                        app.active_session_id,
                        pane.displayed_session_id,
                        pane.session_status,
                        pane.moved_chat(),
                        pane.can_send(),
                        pane.waits_for_answer(),
                        app.center_mode,
                        pane.error_message
                    );
                    app.active_session_id.as_deref() == Some(chat)
                        && pane.displayed_session_id.as_deref() == Some(chat)
                        && drawn == card
                        && pane.can_send()
                        && !pane.waits_for_answer()
                })
                .map_err(|e| e.to_string())
        })
        .await
        .map_err(|e| format!("{chat}: {e}: {seen}"))
    }

    async fn open(&self, cx: &mut AsyncApp, chat: &str, card: bool) -> Result<(), String> {
        self.tell(BackendMsg::SelectSession(chat.to_owned()))?;
        self.ready(cx, chat, card).await
    }

    fn send(&self, cx: &mut AsyncApp, text: &str, then: &str) -> Result<(), String> {
        self.win
            .app
            .update(cx, |app, cx| {
                app.thread_pane.update(cx, |pane, cx| {
                    pane.composer.clear();
                    pane.composer.replace_text_in_range(None, text);
                    pane.trigger_send(cx);
                    pane.composer.replace_text_in_range(None, then);
                    pane.sending()
                })
            })
            .map_err(|e| e.to_string())?
            .then_some(())
            .ok_or_else(|| format!("{text} was not sent"))
    }

    fn typed(&self, cx: &mut AsyncApp) -> Result<String, String> {
        self.win
            .app
            .read_with(cx, |app, cx| {
                app.thread_pane.read(cx).composer.text().to_owned()
            })
            .map_err(|e| e.to_string())
    }

    #[cfg(feature = "gallery-observe")]
    fn click_open(&self, cx: &mut AsyncApp) -> Result<(), String> {
        use crate::thread_pane::moved_chat::OPEN_ID;
        use gpui::{
            Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput,
        };
        self.draw(cx)?;
        let position = self
            .probe
            .lock()
            .expect("probe")
            .get(OPEN_ID)
            .ok_or("the open button is not drawn")?
            .center();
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
            .map_err(|e| e.to_string())
    }

    #[cfg(not(feature = "gallery-observe"))]
    fn click_open(&self, _cx: &mut AsyncApp) -> Result<(), String> {
        Err(
            "click_open requires --features gallery-observe (tools/gallery/gpui-observe.patch)"
                .to_owned(),
        )
    }

    fn holds(&self, chat: &str, text: &str) -> Result<bool, String> {
        let snapshot = self
            .runtime
            .block_on(self.owner.get_session_snapshot(chat, None))
            .map_err(|e| e.to_string())?;
        serde_json::to_string(&snapshot.items)
            .map(|items| items.contains(text))
            .map_err(|e| e.to_string())
    }

    async fn expect_only_in(
        &self,
        cx: &mut AsyncApp,
        text: &str,
        chat: &str,
        not_in: &str,
    ) -> Result<(), String> {
        wait_for_condition(cx, LIMIT, text, |_| self.holds(chat, text)).await?;
        if self.holds(not_in, text)? {
            return Err(format!("{text} is also in the other chat"));
        }
        Ok(())
    }

    async fn listed(&self, cx: &mut AsyncApp, chats: &[&str]) -> Result<(), String> {
        self.win.backend.refresh_snapshot();
        wait_for_condition(cx, LIMIT, "chats listed", |cx| {
            self.win
                .app
                .read_with(cx, |app, cx| {
                    let sessions = &app.task_pane.read(cx).sessions;
                    chats.iter().all(|id| sessions.iter().any(|s| s.id == *id))
                })
                .map_err(|e| e.to_string())
        })
        .await
    }

    fn start(
        &self,
        (provider, model): (&str, &str),
        project: Option<&str>,
        cwd: &Path,
    ) -> Result<String, String> {
        let answer = call(
            &self.owner,
            "/api/sessions",
            &json!({
                "projectId": project,
                "provider": provider,
                "model": model,
                "role": "worker",
                "title": format!("{provider} 대화"),
                "cwd": cwd.display().to_string(),
            }),
        )?;
        answer["sessionId"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| format!("no session id in {answer}"))
    }

    async fn moves_with_the_message(
        &self,
        cx: &mut AsyncApp,
        [old, new, other]: [&str; 3],
    ) -> Result<(), String> {
        self.open(cx, old, false).await?;
        self.relay.answer_messages_from(None);
        self.send(cx, "여기 남는 말", "")?;
        self.ready(cx, old, false).await?;
        self.expect_only_in(cx, "여기 남는 말", old, new).await?;

        self.relay.answer_messages_from(Some((old, new)));
        self.send(cx, "따라갈 말", DRAFT)?;
        self.ready(cx, new, false).await?;
        self.expect_only_in(cx, "따라갈 말", new, old).await?;
        if !self.typed(cx)?.is_empty() {
            return Err("the draft followed the message".to_owned());
        }

        self.open(cx, old, true).await?;
        if self.typed(cx)? != DRAFT {
            return Err(format!("the old chat kept {:?}", self.typed(cx)?));
        }
        self.click_open(cx)?;
        self.ready(cx, new, false).await?;

        self.open(cx, old, true).await?;
        self.relay.answer_messages_from(None);
        self.send(cx, "다시 남는 말", "")?;
        self.ready(cx, old, false).await?;

        self.relay.answer_messages_from(Some((old, new)));
        self.send(cx, "떠난 뒤 넘어갈 말", "")?;
        self.tell(BackendMsg::SelectSession(other.to_owned()))?;
        wait_for_condition(cx, LIMIT, "late move recorded", |cx| {
            self.win
                .app
                .read_with(cx, |app, cx| {
                    app.thread_pane.read(cx).chat_leads_to(old, new)
                })
                .map_err(|e| e.to_string())
        })
        .await?;
        self.ready(cx, other, false).await?;
        self.open(cx, old, true).await?;
        self.expect_only_in(cx, "떠난 뒤 넘어갈 말", new, old).await
    }

    async fn keeps_a_chat_the_list_does_not_have_yet(
        &self,
        cx: &mut AsyncApp,
        later: impl FnOnce() -> Result<String, String>,
    ) -> Result<(), String> {
        let unlisted = "not-listed-yet";
        self.win
            .app
            .update(cx, |app, cx| {
                app.thread_pane
                    .update(cx, |pane, _| pane.expect_listing(unlisted));
                app.select_session(unlisted.to_owned(), cx);
            })
            .map_err(|e| e.to_string())?;
        self.listed(cx, &[&later()?]).await?;
        let active = self
            .win
            .app
            .read_with(cx, |app, _| app.active_session_id.clone())
            .map_err(|e| e.to_string())?;
        if active.as_deref() != Some(unlisted) {
            return Err(format!("left the unlisted chat for {active:?}"));
        }
        Ok(())
    }

    async fn home_keeps_the_new_chat(
        &self,
        cx: &mut AsyncApp,
        new: &str,
        later: impl FnOnce() -> Result<String, String>,
    ) -> Result<(), String> {
        self.tell(BackendMsg::NavigateHome)?;
        let mut home = None;
        wait_for_condition(cx, LIMIT, "home chat", |cx| {
            home = self
                .win
                .app
                .read_with(cx, |app, _| {
                    app.orchestrator_session_id
                        .clone()
                        .filter(|id| app.active_session_id.as_ref() == Some(id))
                })
                .map_err(|e| e.to_string())?;
            Ok(home.is_some())
        })
        .await?;
        let home = home.expect("home chat");
        self.ready(cx, &home, false).await?;
        self.relay.answer_messages_from(Some((home.as_str(), new)));
        self.send(cx, "홈에서 넘어갈 말", "")?;
        self.ready(cx, new, false).await?;
        self.listed(cx, &[new, &later()?]).await?;
        self.ready(cx, new, false).await?;
        self.tell(BackendMsg::NavigateHome)?;
        self.ready(cx, &home, true).await
    }
}

fn call(client: &DeskClient, path: &str, body: &Value) -> Result<Value, String> {
    let config = client.config();
    let (status, answer) = http_json_request(
        config.base_url().as_str(),
        Some(config.token()),
        "POST",
        path,
        Some(body),
    )?;
    if !(200..300).contains(&status) {
        return Err(format!("POST {path}: {status} {answer}"));
    }
    serde_json::from_str(&answer).map_err(|e| format!("POST {path}: {e}: {answer}"))
}

fn git_repo(dir: &Path) -> Result<(), String> {
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["config", "user.name", "Moved Chat Test"],
        &["config", "user.email", "moved-chat@example.com"],
        &["commit", "-q", "--allow-empty", "-m", "init"],
    ] {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .map_err(|e| format!("git {args:?}: {e}"))?;
        if !status.success() {
            return Err(format!("git {args:?}: {status}"));
        }
    }
    Ok(())
}

pub(super) async fn run(
    cx: &mut AsyncApp,
    runtime: &Arc<tokio::runtime::Runtime>,
) -> Result<(), String> {
    let root = create_private_temp_dir("gpui-moved-chat")?;
    let _root = TempDirGuard(root.clone());
    let server = IsolatedRealServer::start(root.clone())?;
    let repo = root.join("repo");
    git_repo(&repo)?;
    let client = |url: &str| {
        DeskConfig::new(url, server.token.as_str())
            .and_then(DeskClient::new)
            .map_err(|e| e.to_string())
    };
    let owner = client(&server.base_url)?;
    let project = call(
        &owner,
        "/api/projects",
        &json!({ "name": "moved-chat", "path": repo.display().to_string() }),
    )?;
    let project = project["project"]["id"]
        .as_str()
        .or_else(|| project["id"].as_str())
        .ok_or_else(|| format!("no project id in {project}"))?
        .to_owned();

    let relay = Relay::start(&server.base_url)?;
    let first = client(&relay.url)?;
    let home = root.join("gpui-client-home");
    let win = cx
        .update(|cx| LiveGpuiWindow::open(cx, runtime, first, &home, 1280.0, 800.0))
        .map_err(|e| e.to_string())??;
    let probe = LayoutProbe::default();
    win.app
        .update(cx, |app, cx| {
            app.thread_pane
                .update(cx, |pane, _| pane.layout_probe = Some(probe.clone()));
        })
        .map_err(|e| e.to_string())?;
    connect(&win, &relay.url, &server.token)?;
    let desk = Desk {
        win,
        probe,
        relay,
        owner,
        runtime: Arc::clone(runtime),
    };

    let mut result = Ok(());
    for provider in PROVIDERS {
        let start = || desk.start(provider, Some(&project), &repo);
        let (old, new, other) = (start()?, start()?, start()?);
        desk.listed(cx, &[&old, &new, &other]).await?;
        result = desk
            .moves_with_the_message(cx, [&old, &new, &other])
            .await
            .map_err(|e| format!("{}: {e}", provider.0));
        if result.is_err() {
            break;
        }
    }
    if result.is_ok() {
        result = desk
            .keeps_a_chat_the_list_does_not_have_yet(cx, || {
                desk.start(PROVIDERS[0], Some(&project), &repo)
            })
            .await;
    }
    if result.is_ok() {
        let new = desk.start(PROVIDERS[0], None, &repo)?;
        desk.listed(cx, &[&new]).await?;
        result = desk
            .home_keeps_the_new_chat(cx, &new, || desk.start(PROVIDERS[0], None, &repo))
            .await
            .map_err(|e| format!("home: {e}"));
    }
    desk.win.shutdown(cx);
    result?;
    println!("GPUI_MOVED_CHAT_PASS {}", PROVIDERS.map(|p| p.0).join(" "));
    Ok(())
}
