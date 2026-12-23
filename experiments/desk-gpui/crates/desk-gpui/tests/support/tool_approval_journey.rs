use std::collections::BTreeSet;

use chrono::Utc;
use gpui::{MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

use super::*;
use crate::bots_pane::LayoutProbe;
use crate::scenarios::state_journey_real_server::provision_mobile_token_named;
use crate::scenarios::state_journey_real_server::read_only_send::Relay;
use crate::thread_pane::session_tool_approvals::ToolApprovalCard;

const APPROVE: &str = "thread-inline-approve";
const REJECT: &str = "thread-inline-reject";
const LIMIT: Duration = Duration::from_secs(45);
const SETTLE: Duration = Duration::from_millis(600);

pub(super) struct Screen<'a> {
    pub(super) cx: &'a mut AsyncApp,
    pub(super) window: AnyWindowHandle,
    pub(super) app: &'a Entity<DeskApp>,
    pub(super) backend: &'a Arc<BackendController>,
    pub(super) base_url: &'a str,
    pub(super) project_id: &'a str,
    pub(super) workspace_dir: &'a Path,
    pub(super) logs_dir: &'a Path,
    pub(super) db: &'a Path,
}

pub(super) async fn verify(mut screen: Screen<'_>) -> Result<(), String> {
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

    approving_runs_the_tool_once(&mut screen, &relay, &probe).await?;
    denying_keeps_the_tool_from_running(&mut screen, &relay, &probe).await?;
    another_device_can_answer_first(&mut screen, &relay).await?;
    nothing_leaves_while_disconnected(&mut screen, &relay, &probe).await?;
    every_provider_gets_the_same_card(&mut screen, &relay, &probe).await?;
    an_expired_request_is_told(&mut screen, &relay, &probe).await?;
    a_read_only_device_is_locked(&mut screen, &relay, &probe).await?;
    a_full_stop_is_told(&mut screen, &relay).await?;
    println!("tool_approval_journey: PASSED");
    Ok(())
}

async fn approving_runs_the_tool_once(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let other = screen.session("다른 대화")?;
    let sid = screen.ask("approve").await?;
    let shown = screen.ready_card("approve").await?;
    ensure(
        shown.item.body.contains("$ touch done-approve"),
        "the command is not on the card",
    )?;
    screen.select(&other).await?;
    screen
        .cards("no card in another conversation", <[_]>::is_empty)
        .await?;
    screen.select(&sid).await?;
    screen.ready_card("approve after coming back").await?;
    screen.press_twice(probe, APPROVE)?;
    screen
        .cards("the approved card is gone", <[_]>::is_empty)
        .await?;
    let ran = screen.logs_dir.join("ran-approve");
    wait_for(screen.cx, "the approved tool ran", LIMIT, |_| {
        Ok(ran.exists())
    })
    .await?;
    wait_turn_completed(screen.cx, screen.base_url, &sid).await?;
    ensure(
        fs::read_to_string(&ran).is_ok_and(|text| text == "ran\n"),
        "the approved tool did not run exactly once",
    )?;
    screen.expect_status(&sid, &["approved", "consumed"])?;
    ensure(
        relay.posts(&decisions(&sid)) == 1,
        "approving did not send exactly one answer",
    )
}

async fn denying_keeps_the_tool_from_running(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let sid = screen.ask("deny").await?;
    screen.ready_card("deny").await?;
    screen.press_twice(probe, REJECT)?;
    screen
        .cards("the denied card is gone", <[_]>::is_empty)
        .await?;
    wait_turn_completed(screen.cx, screen.base_url, &sid).await?;
    let reply = read_reply_log(screen.logs_dir, "reply_tool_deny.json")?;
    ensure(
        reply.first().is_some_and(|step| step["behavior"] == "deny"),
        "the tool was not told about the denial",
    )?;
    ensure(
        !screen.logs_dir.join("ran-deny").exists(),
        "a denied tool ran",
    )?;
    screen.expect_status(&sid, &["denied"])?;
    ensure(
        relay.posts(&decisions(&sid)) == 1,
        "denying did not send exactly one answer",
    )
}

async fn another_device_can_answer_first(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let sid = screen.ask("elsewhere").await?;
    screen.ready_card("elsewhere").await?;
    screen.answer_elsewhere(&sid, "approve")?;
    screen
        .cards("the card answered elsewhere is gone", <[_]>::is_empty)
        .await?;
    screen.expect_told("다른 기기에서 처리")?;
    wait_turn_completed(screen.cx, screen.base_url, &sid).await?;
    ensure(
        relay.posts(&decisions(&sid)) == 0,
        "the app answered a request someone else handled",
    )
}

async fn nothing_leaves_while_disconnected(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let sid = screen.ask("offline").await?;
    screen.ready_card("offline").await?;
    relay.set_cut(true);
    screen
        .cards("the disconnected card is blocked", |cards| {
            blocked_with(cards, "연결이 끊겼어요")
        })
        .await?;
    screen.press_twice(probe, APPROVE)?;
    screen.press_twice(probe, REJECT)?;
    screen.rest(SETTLE).await;
    relay.set_cut(false);
    screen.ready_card("offline after reconnecting").await?;
    screen.rest(SETTLE).await;
    ensure(
        relay.posts(&decisions(&sid)) == 0,
        "an answer pressed while disconnected was sent",
    )?;
    screen.expect_status(&sid, &["pending"])?;
    screen.press_twice(probe, REJECT)?;
    screen
        .cards(
            "the card answered after reconnecting is gone",
            <[_]>::is_empty,
        )
        .await?;
    wait_turn_completed(screen.cx, screen.base_url, &sid).await?;
    screen.expect_status(&sid, &["denied"])?;
    ensure(
        relay.posts(&decisions(&sid)) == 1,
        "reconnecting did not leave exactly one answer",
    )
}

async fn every_provider_gets_the_same_card(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let sid = screen.session("여러 프로바이더")?;
    let providers = ["claude", "codex", "agy", "never-seen-local"];
    for provider in providers {
        screen.store_request(&sid, provider, Duration::from_secs(600))?;
    }
    screen.select(&sid).await?;
    let cards = screen
        .cards("a card for every provider", |cards| {
            cards.len() == providers.len() && cards.iter().all(|card| card.enabled)
        })
        .await?;
    let looks: BTreeSet<_> = cards
        .iter()
        .map(|card| (&card.item.title, &card.item.body, &card.item.kind))
        .collect();
    ensure(looks.len() == 1, "providers do not share one card")?;
    for left in (0..providers.len()).rev() {
        screen.press_twice(probe, REJECT)?;
        screen
            .cards("the next provider's card", |cards| {
                cards.len() == left && cards.iter().all(|card| card.enabled)
            })
            .await?;
    }
    screen.expect_status(&sid, &["denied"])?;
    ensure(
        relay.posts(&decisions(&sid)) == providers.len(),
        "a provider's answer was lost or repeated",
    )
}

async fn an_expired_request_is_told(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let sid = screen.session("시간이 지난 요청")?;
    let life = Duration::from_secs(8);
    screen.store_request(&sid, "never-seen-local", life)?;
    screen.select(&sid).await?;
    screen.ready_card("short-lived").await?;
    screen.rest(life).await;
    screen.press_twice(probe, APPROVE)?;
    screen
        .cards("the expired card is gone", <[_]>::is_empty)
        .await?;
    screen.expect_told("승인 시간 지남")?;
    screen.expect_status(&sid, &["expired"])?;
    ensure(
        relay.posts(&decisions(&sid)) == 1,
        "an expired request was answered again",
    )
}

async fn a_read_only_device_is_locked(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let token = provision_mobile_token_named(
        screen.base_url,
        HOST_TOKEN,
        "mobile:readonly",
        "read-only-approvals",
    )?;
    let sid = screen.session("보기 전용")?;
    screen.store_request(&sid, "never-seen-local", Duration::from_secs(600))?;
    screen.connect(&relay.url, &token)?;
    screen.select(&sid).await?;
    screen.ready_card("read-only").await?;
    screen.press_twice(probe, APPROVE)?;
    screen
        .cards("the read-only card is locked", |cards| {
            blocked_with(cards, "보기 전용")
        })
        .await?;
    screen.press_twice(probe, APPROVE)?;
    screen.press_twice(probe, REJECT)?;
    screen.rest(SETTLE).await;
    screen.expect_status(&sid, &["pending"])?;
    ensure(
        relay.posts(&decisions(&sid)) == 1,
        "a locked read-only card still sent an answer",
    )?;
    screen.connect(&relay.url, HOST_TOKEN)
}

async fn a_full_stop_is_told(screen: &mut Screen<'_>, relay: &Relay) -> Result<(), String> {
    let sid = screen.ask("stop").await?;
    screen.ready_card("stop").await?;
    let (status, body) = http_json(
        screen.base_url,
        "POST",
        "/api/bots/estop",
        HOST_TOKEN,
        Some(&json!({ "active": true })),
    );
    ensure(status == 200, &format!("full stop HTTP {status}: {body}"))?;
    screen
        .cards("the stopped card is gone", <[_]>::is_empty)
        .await?;
    screen.expect_told("전체 정지")?;
    screen.expect_status(&sid, &["expired"])?;
    ensure(
        !screen.logs_dir.join("ran-stop").exists() && relay.posts(&decisions(&sid)) == 0,
        "a stopped request was answered",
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

    async fn ask(&mut self, case: &str) -> Result<String, String> {
        let sid = self.session(case)?;
        self.select(&sid).await?;
        send_session_message(self.base_url, &sid, &format!("SCENARIO:TOOL:{case}"))?;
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
        wait_for(self.cx, "the conversation is open", LIMIT, |cx| {
            app.read_with(cx, |app, cx| {
                app.thread_pane.read(cx).session_id.as_deref() == Some(sid)
            })
            .map_err(|e| e.to_string())
        })
        .await
    }

    async fn cards(
        &mut self,
        label: &str,
        mut wanted: impl FnMut(&[ToolApprovalCard]) -> bool,
    ) -> Result<Vec<ToolApprovalCard>, String> {
        let (app, window) = (self.app, self.window);
        let mut seen = Vec::new();
        wait_for(self.cx, label, LIMIT, |cx| {
            draw_window(window, cx)?;
            seen = app
                .read_with(cx, |app, cx| app.thread_pane.read(cx).approval_cards())
                .map_err(|e| e.to_string())?;
            Ok(wanted(&seen))
        })
        .await
        .map_err(|e| format!("{e}; cards on screen: {seen:?}"))?;
        Ok(seen)
    }

    async fn ready_card(&mut self, case: &str) -> Result<ToolApprovalCard, String> {
        self.cards(
            &format!("one ready card for {case}"),
            |cards| matches!(cards, [card] if card.enabled),
        )
        .await?
        .pop()
        .ok_or_else(|| format!("no card for {case}"))
    }

    fn press_twice(&mut self, probe: &LayoutProbe, button: &'static str) -> Result<(), String> {
        self.app
            .read_with(self.cx, |app, cx| {
                let pane = app.thread_pane.read(cx);
                if pane.approval_cards().len() == 1 {
                    pane.approvals_scroll_handle.scroll_to_bottom();
                } else {
                    pane.approvals_scroll_handle.set_offset(Point::default());
                }
            })
            .map_err(|e| e.to_string())?;
        draw_window(self.window, self.cx)?;
        draw_window(self.window, self.cx)?;
        let position = probe
            .lock()
            .map_err(|e| e.to_string())?
            .get(button)
            .ok_or_else(|| format!("{button} is not drawn"))?
            .center();
        self.window
            .update(self.cx, |_, window, cx| {
                let modifiers = Modifiers::default();
                window.dispatch_event(
                    PlatformInput::MouseMove(MouseMoveEvent {
                        position,
                        pressed_button: None,
                        modifiers,
                    }),
                    cx,
                );
                for _ in 0..2 {
                    window.dispatch_event(
                        PlatformInput::MouseDown(MouseDownEvent {
                            button: MouseButton::Left,
                            position,
                            modifiers,
                            click_count: 1,
                            first_mouse: false,
                        }),
                        cx,
                    );
                    window.dispatch_event(
                        PlatformInput::MouseUp(MouseUpEvent {
                            button: MouseButton::Left,
                            position,
                            modifiers,
                            click_count: 1,
                        }),
                        cx,
                    );
                }
            })
            .map_err(|e| e.to_string())
    }

    async fn rest(&mut self, time: Duration) {
        self.cx.background_executor().timer(time).await;
    }

    fn records(&self, sid: &str) -> Result<Vec<Value>, String> {
        let (status, body) = http_json(
            self.base_url,
            "GET",
            &format!("/api/sessions/{sid}/tool-approvals"),
            HOST_TOKEN,
            None,
        );
        body["approvals"]
            .as_array()
            .filter(|_| status == 200)
            .cloned()
            .ok_or_else(|| format!("tool approvals HTTP {status}: {body}"))
    }

    fn expect_status(&self, sid: &str, wanted: &[&str]) -> Result<(), String> {
        let records = self.records(sid)?;
        let all = !records.is_empty()
            && records.iter().all(|record| {
                record["status"]
                    .as_str()
                    .is_some_and(|status| wanted.contains(&status))
            });
        ensure(
            all,
            &format!("wanted {wanted:?} on the server: {records:?}"),
        )
    }

    fn answer_elsewhere(&self, sid: &str, decision: &str) -> Result<(), String> {
        let records = self.records(sid)?;
        let record = records.first().ok_or("no request on the server")?;
        let id = record["approvalId"].as_str().ok_or("no approval id")?;
        let (status, body) = http_json(
            self.base_url,
            "POST",
            &format!("/api/sessions/{sid}/tool-approvals/{id}/decision"),
            HOST_TOKEN,
            Some(&json!({ "decision": decision, "actionHash": record["actionHash"] })),
        );
        ensure(
            status == 200,
            &format!("answering elsewhere HTTP {status}: {body}"),
        )
    }

    fn expect_told(&mut self, wanted: &str) -> Result<(), String> {
        let told = self
            .app
            .read_with(self.cx, |app, cx| {
                app.thread_pane
                    .read(cx)
                    .folded_approvals
                    .last()
                    .map(|record| format!("{} {}", record.title, record.person_outcome_text()))
            })
            .map_err(|e| e.to_string())?;
        ensure(
            told.as_deref().is_some_and(|text| text.contains(wanted)),
            &format!("wanted {wanted} in the result line: {told:?}"),
        )
    }

    fn store_request(&self, sid: &str, provider: &str, life: Duration) -> Result<(), String> {
        let now = Utc::now();
        let id = format!(
            "stored-{provider}-{}",
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let sql = format!(
            "INSERT INTO session_tool_approvals (approval_id, session_id, turn_id, provider, \
             request_id, tool_name, tool_input_json, risk_level, action_hash, status, created_at, \
             expires_at) VALUES ('{id}', '{sid}', 'turn-{id}', '{provider}', 'req-{id}', \
             'local_tool', '{{\"command\":\"make check\"}}', 'medium', '{hash}', 'pending', \
             '{created}', '{expires}');",
            hash = "a".repeat(64),
            created = now.to_rfc3339(),
            expires = (now + life).to_rfc3339(),
        );
        let output = Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(self.db)
            .arg(sql)
            .output()
            .map_err(|e| format!("spawn sqlite3: {e}"))?;
        ensure(
            output.status.success(),
            &format!(
                "store a request: {}",
                String::from_utf8_lossy(&output.stderr)
            ),
        )
    }
}

fn decisions(sid: &str) -> String {
    format!("/api/sessions/{sid}/tool-approvals/")
}

fn blocked_with(cards: &[ToolApprovalCard], reason: &str) -> bool {
    matches!(cards, [card] if !card.enabled && card.notice.is_some_and(|text| text.contains(reason)))
}

fn ensure(ok: bool, message: &str) -> Result<(), String> {
    ok.then_some(()).ok_or_else(|| message.to_string())
}
