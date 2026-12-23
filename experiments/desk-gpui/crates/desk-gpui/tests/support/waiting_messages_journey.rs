#[path = "waiting_messages_pane.rs"]
mod waiting_messages_pane;

use super::*;
use crate::bots_pane::LayoutProbe;
use crate::scenarios::state_journey_real_server::provision_mobile_token_named;
use crate::scenarios::state_journey_real_server::read_only_send::Relay;

const LIMIT: Duration = Duration::from_secs(45);
const SETTLE: Duration = Duration::from_millis(800);
const WAITING: &str = "대기 중";
const NOT_SENT: &str = "보내지 않음";
const NO_PERMISSION: &str = "이 대화에 메시지를 보낼 권한이 없어요.";

pub(super) struct Screen<'a> {
    pub(super) cx: &'a mut AsyncApp,
    pub(super) window: AnyWindowHandle,
    pub(super) app: &'a Entity<DeskApp>,
    pub(super) backend: &'a Arc<BackendController>,
    pub(super) base_url: &'a str,
    pub(super) project_id: &'a str,
    pub(super) workspace_dir: &'a Path,
    pub(super) logs_dir: &'a Path,
}

pub(super) async fn verify(mut screen: Screen<'_>) -> Result<(), String> {
    let pane = waiting_messages_pane::verify(screen.cx);
    if let Err(error) = &pane {
        println!("waiting_messages_pane: FAILED {error}");
    }
    with_the_real_server(&mut screen).await?;
    pane?;
    println!("waiting_messages_journey: PASSED");
    Ok(())
}

async fn with_the_real_server(screen: &mut Screen<'_>) -> Result<(), String> {
    let probe = LayoutProbe::default();
    let relay = Relay::start(screen.base_url)?;
    screen
        .app
        .update(screen.cx, |app, cx| {
            app.thread_pane
                .update(cx, |pane, _| pane.layout_probe = Some(probe.clone()));
        })
        .map_err(|e| e.to_string())?;
    screen.connect(&relay.url, HOST_TOKEN)?;

    messages_arrive_in_order_and_once(screen, &relay).await?;
    a_failed_run_does_not_lose_the_next_message(screen, &relay).await?;
    reopening_keeps_the_waiting_message(screen, &relay).await?;
    stopping_keeps_the_text_and_says_it_was_not_sent(screen, &relay).await?;
    a_waiting_message_can_be_deleted(screen).await?;
    a_waiting_message_can_be_sent_ahead(screen).await?;
    a_message_left_after_archiving_can_be_sent(screen).await?;
    nothing_is_queued_while_disconnected(screen, &relay).await?;
    a_read_only_device_keeps_its_text(screen, &relay, &probe).await
}

async fn messages_arrive_in_order_and_once(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.start_run("order", "hold").await?;
    screen.enter("QUEUE:order:second:go").await?;
    screen.label("order:second", Some(WAITING)).await?;
    screen.enter("QUEUE:order:third:go").await?;
    screen.label("order:third", Some(WAITING)).await?;
    screen.label("order:second", Some(WAITING)).await?;
    ensure(
        screen.delivered("order") == ["first"],
        "a waiting message ran before the current answer ended",
    )?;
    ensure(
        relay.posts(&messages(&sid)) == 3,
        "three messages were not sent exactly once each",
    )?;
    screen.release("order")?;
    screen
        .wait_delivered("order", &["first", "second", "third"])
        .await?;
    screen.label("order:second", None).await?;
    screen.label("order:third", None).await?;
    screen.settled(&sid, &["completed"; 3]).await?;
    screen.rest(SETTLE).await;
    ensure(
        screen.delivered("order") == ["first", "second", "third"]
            && relay.posts(&messages(&sid)) == 3,
        "a queued message was delivered or sent again",
    )
}

async fn a_failed_run_does_not_lose_the_next_message(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.start_run("broken", "fail").await?;
    screen.enter("QUEUE:broken:second:go").await?;
    screen.label("broken:second", Some(WAITING)).await?;
    screen.release("broken")?;
    screen
        .wait_delivered("broken", &["first", "second"])
        .await?;
    screen.label("broken:second", None).await?;
    screen.settled(&sid, &["failed", "completed"]).await?;
    ensure(
        relay.posts(&messages(&sid)) == 2,
        "the failed run made the app send again",
    )
}

async fn reopening_keeps_the_waiting_message(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.start_run("reopen", "hold").await?;
    screen.enter("QUEUE:reopen:second:go").await?;
    screen.label("reopen:second", Some(WAITING)).await?;
    let other = screen.session("다른 대화")?;
    screen.select(&other).await?;
    screen.connect(&relay.url, HOST_TOKEN)?;
    screen.select(&sid).await?;
    screen.label("reopen:second", Some(WAITING)).await?;
    screen.release("reopen")?;
    screen
        .wait_delivered("reopen", &["first", "second"])
        .await?;
    screen.label("reopen:second", None).await?;
    screen.settled(&sid, &["completed"; 2]).await?;
    ensure(
        relay.posts(&messages(&sid)) == 2,
        "opening the conversation again sent the message again",
    )
}

async fn stopping_keeps_the_text_and_says_it_was_not_sent(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.start_run("stopped", "hold").await?;
    screen.enter("QUEUE:stopped:second:go").await?;
    screen.label("stopped:second", Some(WAITING)).await?;
    screen
        .app
        .update(screen.cx, |app, cx| {
            app.thread_pane.update(cx, |pane, cx| pane.press_stop(cx));
        })
        .map_err(|e| e.to_string())?;
    screen.label("stopped:second", Some(NOT_SENT)).await?;
    screen.release("stopped")?;
    screen.rest(SETTLE).await;
    ensure(
        screen.delivered("stopped") == ["first"] && relay.posts(&messages(&sid)) == 2,
        "a message cancelled by stopping still ran or was sent again",
    )
}

async fn a_waiting_message_can_be_deleted(screen: &mut Screen<'_>) -> Result<(), String> {
    let sid = screen.start_run("delete", "hold").await?;
    screen.enter("QUEUE:delete:second:go").await?;
    let id = screen.kept("delete:second").await?;
    screen.on_pane(|pane, cx| pane.press_delete_kept(&id, cx))?;
    screen.rest(SETTLE).await;
    ensure(
        screen.server_queue(&sid) == [id.clone()],
        "pressing delete removed the message before it was confirmed",
    )?;
    screen.on_pane(|pane, cx| pane.confirm_delete_kept(&id, cx))?;
    screen
        .until("the deleted message left the list", |pane| {
            pane.current_kept_messages().is_empty()
        })
        .await?;
    screen.label("delete:second", Some(NOT_SENT)).await?;
    ensure(
        screen.server_queue(&sid).is_empty(),
        "the server still holds the deleted message",
    )?;
    screen.release("delete")?;
    screen.rest(SETTLE).await;
    ensure(
        screen.delivered("delete") == ["first"],
        "a deleted message still ran",
    )
}

async fn a_waiting_message_can_be_sent_ahead(screen: &mut Screen<'_>) -> Result<(), String> {
    let sid = screen.start_run("ahead", "hold").await?;
    screen.enter("QUEUE:ahead:second:go").await?;
    screen.enter("QUEUE:ahead:third:go").await?;
    let id = screen.kept("ahead:third").await?;
    screen.on_pane(|pane, cx| pane.press_send_kept(&id, cx))?;
    screen
        .wait_delivered("ahead", &["first", "third", "second"])
        .await?;
    screen
        .until("nothing is left waiting", |pane| {
            pane.current_kept_messages().is_empty() && pane.current_kept_error().is_none()
        })
        .await?;
    ensure(
        screen.server_queue(&sid).is_empty(),
        "the server still holds a message that ran",
    )
}

async fn a_message_left_after_archiving_can_be_sent(screen: &mut Screen<'_>) -> Result<(), String> {
    let sid = screen.start_run("kept", "hold").await?;
    screen.enter("QUEUE:kept:second:go").await?;
    let id = screen.kept("kept:second").await?;
    let other = screen.session("보관 전에 여는 대화")?;
    screen.select(&other).await?;
    screen.post(
        &format!("/api/sessions/{sid}/archive"),
        &json!({ "force": false }),
    )?;
    screen.post(&format!("/api/sessions/{sid}/unarchive"), &json!({}))?;
    screen.rest(SETTLE).await;
    ensure(
        screen.delivered("kept") == ["first"],
        "restoring the conversation sent the waiting message by itself",
    )?;
    screen.select(&sid).await?;
    screen
        .until("the restored conversation lists what was left", |pane| {
            pane.current_kept_messages()
                .iter()
                .any(|(listed, _)| listed == &id)
                && !crate::thread_pane::can_interrupt_session(&pane.session_status)
        })
        .await?;
    screen.on_pane(|pane, cx| pane.press_send_kept(&id, cx))?;
    screen.wait_delivered("kept", &["first", "second"]).await?;
    screen
        .until("the sent message left the list", |pane| {
            pane.current_kept_messages().is_empty() && pane.current_kept_error().is_none()
        })
        .await
}

async fn nothing_is_queued_while_disconnected(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.start_run("offline", "hold").await?;
    relay.set_cut(true);
    screen.connected(false).await?;
    let draft = "QUEUE:offline:second:go";
    screen.press_enter(draft)?;
    screen
        .until("the text comes back", |pane| pane.composer.text() == draft)
        .await?;
    ensure(
        screen
            .app
            .read_with(screen.cx, |app, _| app.action_notice.is_some())
            .map_err(|e| e.to_string())?,
        "the app did not say why the message was not sent",
    )?;
    relay.set_cut(false);
    screen.connected(true).await?;
    screen.rest(SETTLE).await;
    ensure(
        relay.posts(&messages(&sid)) == 1,
        "a message pressed while disconnected was sent later",
    )?;
    screen
        .until("the draft and the conversation are back", |pane| {
            pane.composer.text() == draft && pane.can_send()
        })
        .await?;
    screen.enter(draft).await?;
    screen.label("offline:second", Some(WAITING)).await?;
    screen.release("offline")?;
    screen
        .wait_delivered("offline", &["first", "second"])
        .await?;
    screen.settled(&sid, &["completed"; 2]).await
}

async fn a_read_only_device_keeps_its_text(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let token = provision_mobile_token_named(
        screen.base_url,
        HOST_TOKEN,
        "mobile:readonly",
        "read-only-queue",
    )?;
    let sid = screen.start_run("readonly", "hold").await?;
    screen.connect(&relay.url, &token)?;
    let connection = screen.backend.connection_generation();
    screen
        .until("the read-only connection is in use", |pane| {
            pane.send_connection() == Some(connection)
        })
        .await?;
    screen.select(&sid).await?;
    screen
        .until("the conversation is ready", |pane| pane.can_send())
        .await?;
    probe
        .lock()
        .map_err(|e| e.to_string())?
        .remove("thread-recovery-row");
    let text = "QUEUE:readonly:second:go";
    screen.press_enter(text)?;
    let (window, seen) = (screen.window, probe.clone());
    wait_for(screen.cx, "the refused message is shown", LIMIT, |cx| {
        draw_window(window, cx)?;
        Ok(seen
            .lock()
            .map_err(|e| e.to_string())?
            .contains_key("thread-recovery-row"))
    })
    .await?;
    let refused = screen
        .app
        .read_with(screen.cx, |app, cx| {
            app.thread_pane.read(cx).refused_sends()
        })
        .map_err(|e| e.to_string())?;
    ensure(
        refused == [(text.to_string(), NO_PERMISSION.to_string())],
        &format!("the text or the reason is missing: {refused:?}"),
    )?;
    ensure(
        relay.posts(&messages(&sid)) == 2,
        "the server was never asked, so the refusal proves nothing",
    )?;
    screen.connect(&relay.url, HOST_TOKEN)?;
    screen.release("readonly")?;
    screen.settled(&sid, &["completed"]).await?;
    ensure(
        screen.delivered("readonly") == ["first"],
        "a read-only device queued a message",
    )
}

impl Screen<'_> {
    fn connect(&mut self, url: &str, token: &str) -> Result<(), String> {
        let client = DeskConfig::new(url, token)
            .and_then(DeskClient::new)
            .map_err(|e| e.to_string())?;
        self.backend.connect_client(client);
        self.backend
            .ui_tx
            .try_send(BackendMsg::ServerReady {
                generation: self.backend.connection_generation(),
                auto_discovered: false,
                connection_mode: ConnectionMode::Local {
                    is_standalone: true,
                    identity: None,
                },
                initial_host_mode: Some(HostMode::Normal),
            })
            .map_err(|e| e.to_string())
    }

    fn session(&self, title: &str) -> Result<String, String> {
        create_supervised_session(self.base_url, self.project_id, self.workspace_dir, title)
    }

    async fn start_run(&mut self, case: &str, mode: &str) -> Result<String, String> {
        let sid = self.session(case)?;
        self.select(&sid).await?;
        self.until("the conversation is ready", |pane| pane.can_send())
            .await?;
        self.enter(&format!("QUEUE:{case}:first:{mode}")).await?;
        self.wait_delivered(case, &["first"]).await?;
        self.until("the answer is running", |pane| {
            crate::thread_pane::can_interrupt_session(&pane.session_status)
        })
        .await?;
        Ok(sid)
    }

    async fn select(&mut self, sid: &str) -> Result<(), String> {
        let app = self.app;
        wait_for(self.cx, "the conversation is listed", LIMIT, |cx| {
            app.read_with(cx, |app, _| app.sessions_meta.contains_key(sid))
                .map_err(|e| e.to_string())
        })
        .await?;
        self.backend
            .ui_tx
            .try_send(BackendMsg::SelectSession(sid.to_string()))
            .map_err(|e| e.to_string())?;
        self.until("the conversation is open", |pane| {
            pane.session_id.as_deref() == Some(sid) && pane.controls_ready()
        })
        .await
    }

    async fn enter(&mut self, text: &str) -> Result<(), String> {
        self.press_enter(text)?;
        self.until("the message was taken", |pane| {
            pane.composer.text().is_empty() && !pane.sending()
        })
        .await
    }

    fn press_enter(&mut self, text: &str) -> Result<(), String> {
        let pane = self
            .app
            .read_with(self.cx, |app, _| app.thread_pane.clone())
            .map_err(|e| e.to_string())?;
        self.window
            .update(self.cx, |_, window, cx| {
                pane.update(cx, |pane, cx| {
                    pane.composer.clear();
                    pane.composer.replace_text_in_range(None, text);
                    pane.focus_composer(window, cx);
                });
                window.refresh();
                window.draw(cx).clear();
                for _ in 0..2 {
                    window.dispatch_keystroke(keystroke("enter", false), cx);
                }
            })
            .map_err(|e| e.to_string())
    }

    async fn until(
        &mut self,
        label: &str,
        mut wanted: impl FnMut(&crate::thread_pane::ThreadPane) -> bool,
    ) -> Result<(), String> {
        let (app, window) = (self.app, self.window);
        wait_for(self.cx, label, LIMIT, |cx| {
            draw_window(window, cx)?;
            app.read_with(cx, |app, cx| wanted(app.thread_pane.read(cx)))
                .map_err(|e| e.to_string())
        })
        .await
    }

    async fn kept(&mut self, name: &str) -> Result<String, String> {
        let needle = format!("QUEUE:{name}:");
        let mut id = None;
        self.until(&format!("{name} listed as waiting"), |pane| {
            id = pane
                .current_kept_messages()
                .into_iter()
                .find(|(_, text)| text.contains(&needle))
                .map(|(id, _)| id);
            id.is_some()
        })
        .await?;
        id.ok_or_else(|| format!("{name} has no id"))
    }

    fn on_pane(
        &mut self,
        run: impl FnOnce(
            &mut crate::thread_pane::ThreadPane,
            &mut gpui::Context<crate::thread_pane::ThreadPane>,
        ),
    ) -> Result<(), String> {
        self.app
            .update(self.cx, |app, cx| app.thread_pane.update(cx, run))
            .map_err(|e| e.to_string())
    }

    fn server_queue(&self, sid: &str) -> Vec<String> {
        let path = format!("/api/sessions/{sid}/queue");
        let (_, body) = http_json(self.base_url, "GET", &path, HOST_TOKEN, None);
        body["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|message| message["id"].as_str().map(str::to_string))
            .collect()
    }

    fn post(&self, path: &str, body: &Value) -> Result<(), String> {
        let (status, reply) = http_json(self.base_url, "POST", path, HOST_TOKEN, Some(body));
        ensure(
            (200..300).contains(&status),
            &format!("{path} answered {status}: {reply}"),
        )
    }

    async fn label(&mut self, name: &str, wanted: Option<&str>) -> Result<(), String> {
        let needle = format!("QUEUE:{name}:");
        self.until(&format!("{name} shown as {wanted:?}"), |pane| {
            let mut shown = pane.items.iter().filter(|item| item.body.contains(&needle));
            let (Some(item), None) = (shown.next(), shown.next()) else {
                return false;
            };
            let meta = item.meta.as_deref().unwrap_or_default();
            match wanted {
                Some(label) => meta.starts_with(label),
                None => !meta.contains(WAITING) && !meta.contains(NOT_SENT),
            }
        })
        .await
    }

    async fn connected(&mut self, wanted: bool) -> Result<(), String> {
        let app = self.app;
        wait_for(self.cx, "the connection state", LIMIT, |cx| {
            app.read_with(cx, |app, _| {
                app.surface_state.connection.connected == wanted
            })
            .map_err(|e| e.to_string())
        })
        .await
    }

    async fn rest(&mut self, time: Duration) {
        self.cx.background_executor().timer(time).await;
    }

    fn delivered(&self, case: &str) -> Vec<String> {
        fs::read_to_string(self.logs_dir.join(format!("queue-{case}")))
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    }

    fn release(&self, case: &str) -> Result<(), String> {
        fs::write(self.logs_dir.join(format!("release-{case}")), "").map_err(|e| e.to_string())
    }

    async fn wait_delivered(&mut self, case: &str, wanted: &[&str]) -> Result<(), String> {
        let log = self.logs_dir.join(format!("queue-{case}"));
        wait_for(self.cx, &format!("{case} ran {wanted:?}"), LIMIT, |_| {
            Ok(fs::read_to_string(&log).is_ok_and(|text| text.lines().eq(wanted.iter().copied())))
        })
        .await
    }

    async fn settled(&mut self, sid: &str, wanted: &[&str]) -> Result<(), String> {
        let base_url = self.base_url;
        let mut seen = Value::Null;
        wait_for(self.cx, &format!("turns {wanted:?}"), LIMIT, |_| {
            let path = format!("/api/sessions/{sid}");
            let (status, body) = http_json(base_url, "GET", &path, HOST_TOKEN, None);
            seen = body["turns"].clone();
            Ok(status == 200
                && seen.as_array().is_some_and(|turns| {
                    turns
                        .iter()
                        .map(|turn| turn["status"].as_str().unwrap_or_default())
                        .eq(wanted.iter().copied())
                }))
        })
        .await
        .map_err(|e| format!("{e}; server turns: {seen}"))
    }
}

fn messages(sid: &str) -> String {
    format!("/api/sessions/{sid}/messages")
}

fn ensure(ok: bool, message: &str) -> Result<(), String> {
    ok.then_some(()).ok_or_else(|| message.to_string())
}
