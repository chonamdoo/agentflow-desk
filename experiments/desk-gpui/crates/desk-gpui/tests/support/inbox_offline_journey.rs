use gpui::{Bounds, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent, PlatformInput};

use super::tool_approval_journey::{Screen, blocked_with, ensure, ready};
use super::*;
use crate::bots_pane::LayoutProbe;
use crate::inbox_pane::InboxPane;
use crate::inbox_pane::inbox_connection::InboxRecheck;
use crate::scenarios::state_journey_real_server::read_only_send::Relay;

const CARD: &str = "inbox-row-0-card";
const ACTIONS: &str = "inbox-row-0-actions";
const RECHECK: &str = "inbox-recheck";
const LIMIT: Duration = Duration::from_secs(45);
const SETTLE: Duration = Duration::from_millis(600);
const FAILED_CHECK: Duration = Duration::from_secs(4);
const FIRST_BUTTON_INSET: f32 = 8.0;
const COLUMNS: u16 = 16;
const ROWS: u16 = 4;

pub(super) async fn verify(screen: &mut Screen<'_>) -> Result<(), String> {
    let probe = LayoutProbe::default();
    let relay = Relay::start(screen.base_url)?;
    aim_at(screen, &relay.url, Some(probe.clone()))?;
    screen.connect(&relay.url, HOST_TOKEN)?;

    nothing_leaves_while_the_inbox_is_disconnected(screen, &relay, &probe).await?;
    what_ended_meanwhile_is_told(screen, &relay).await?;
    questions_that_ended_meanwhile_are_told(screen, &relay).await?;
    reconnecting_by_hand_reads_again(screen, &relay, &probe).await?;
    the_same_request_in_the_conversation_is_blocked_too(screen, &relay).await?;

    let direct = screen.base_url;
    aim_at(screen, direct, None)?;
    screen.connect(direct, HOST_TOKEN)?;
    println!("inbox_offline_journey: PASSED");
    Ok(())
}

async fn nothing_leaves_while_the_inbox_is_disconnected(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let id = "offline-approve";
    only(screen, &[(id, "끊긴 동안 누르는 요청")]).await?;
    select(screen, id)?;
    relay.set_cut(true);
    pane(screen, "the disconnected inbox is blocked", |pane| {
        pane.actions_blocked()
            && pane
                .connection
                .notice()
                .is_some_and(|text| text.contains("현재 승인 상태를 다시 확인하세요"))
    })
    .await?;
    ensure(
        screen
            .app
            .read_with(screen.cx, |app, cx| {
                app.inbox_pane
                    .read(cx)
                    .selected_detail_item()
                    .is_some_and(|item| item.body.contains("+새 줄"))
            })
            .map_err(|e| e.to_string())?,
        "the change preview is gone while disconnected",
    )?;
    press_everywhere(screen, probe)?;
    let answered = screen
        .app
        .update(screen.cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, _| {
                let item = pane.open_items.first().cloned();
                item.is_none_or(|item| {
                    pane.decide(&item, true) || pane.decide(&item, false) || pane.dismiss(&item.id)
                })
            })
        })
        .map_err(|e| e.to_string())?;
    ensure(!answered, "a disconnected inbox accepted an answer")?;
    screen.rest(SETTLE).await;
    relay.set_cut(false);
    live(screen).await?;
    screen.rest(SETTLE).await;
    ensure(
        sent(relay, id) == 0,
        "an answer pressed while disconnected was sent",
    )?;
    ensure(
        record(screen, id)?["status"] == "open",
        "the request changed without an answer",
    )?;
    press_first_action(screen, probe)?;
    pane(screen, "the approved request is gone", |pane| {
        pane.open_items.is_empty()
    })
    .await?;
    let saved = saved(screen, id).await?;
    ensure(
        saved["resolution"]["approved"] == true && sent(relay, id) == 1,
        &format!("approving after reconnecting was not saved once: {saved}"),
    )
}

async fn what_ended_meanwhile_is_told(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let ended = [
        ("ended-approved", "먼저 승인된 요청"),
        ("ended-declined", "먼저 거절된 요청"),
        ("ended-hidden", "먼저 숨긴 요청"),
    ];
    let left = ("ended-left", "아직 남은 요청");
    only(screen, &[ended[0], ended[1], ended[2], left]).await?;
    screen.sql(&format!(
        "UPDATE inbox_items SET kind = 'triage' WHERE id = '{}';",
        ended[1].0
    ))?;
    select(screen, ended[0].0)?;
    relay.set_cut(true);
    pane(screen, "the inbox is blocked", InboxPane::actions_blocked).await?;
    post(
        screen,
        &format!("/api/inbox/{}/resolve", ended[0].0),
        &json!({ "approved": true }),
    )?;
    post(
        screen,
        &format!("/api/automations/triage/{}/decline", ended[1].0),
        &json!({}),
    )?;
    post(
        screen,
        "/api/inbox/dismiss",
        &json!({ "ids": [ended[2].0] }),
    )?;
    relay.set_cut(false);
    live(screen).await?;
    let (told, open, selected) = screen
        .app
        .read_with(screen.cx, |app, cx| {
            let pane = app.inbox_pane.read(cx);
            (
                pane.status_notice.clone().unwrap_or_default(),
                pane.open_items.clone(),
                pane.selected_item_id.clone(),
            )
        })
        .map_err(|e| e.to_string())?;
    for wanted in [
        "‘먼저 승인된 요청’ 승인됨",
        "‘먼저 거절된 요청’ 거절됨",
        "‘먼저 숨긴 요청’ 숨김",
    ] {
        ensure(
            told.contains(wanted),
            &format!("{wanted} was not told: {told}"),
        )?;
    }
    ensure(
        matches!(open.as_slice(), [item] if item.id == left.0) && selected.is_none(),
        &format!("ended requests are still listed: {open:?}, selected {selected:?}"),
    )?;
    ensure(
        ended.iter().all(|(id, _)| sent(relay, id) == 0),
        "the app answered a request that had ended",
    )
}

async fn questions_that_ended_meanwhile_are_told(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    only(screen, &[]).await?;
    let stopped = question(screen, "멈출 대화").await?;
    let cancelled = question(screen, "취소할 대화").await?;
    let (first, second) = (stopped.clone(), cancelled.clone());
    screen.backend.refresh_snapshot();
    pane(screen, "both questions are listed", move |pane| {
        [&first, &second].iter().all(|wanted| {
            pane.open_items
                .iter()
                .any(|item| item.id == wanted["id"].as_str().unwrap_or_default())
        })
    })
    .await?;
    let before = screen
        .app
        .read_with(screen.cx, |app, cx| {
            let pane = app.inbox_pane.read(cx);
            (pane.open_items.clone(), pane.question_metas.clone())
        })
        .map_err(|e| e.to_string())?;
    screen
        .select(stopped["sessionId"].as_str().unwrap_or_default())
        .await?;
    question_in_conversation(screen, true).await?;
    relay.set_cut(true);
    pane(screen, "the inbox is blocked", InboxPane::actions_blocked).await?;
    question_in_conversation(screen, false).await?;
    let text = |item: &Value, name: &str| item[name].as_str().unwrap_or_default().to_string();
    post(
        screen,
        &format!("/api/sessions/{}/interrupt", text(&stopped, "sessionId")),
        &json!({}),
    )?;
    post(
        screen,
        &format!("/api/sessions/{}/respond", text(&cancelled, "sessionId")),
        &json!({ "requestId": text(&cancelled, "requestId"), "response": { "kind": "cancel" } }),
    )?;
    for (item, kind) in [(&stopped, "expired"), (&cancelled, "cancel")] {
        let ended = settled(screen, &text(item, "id")).await?;
        ensure(
            ended["status"] == "dismissed" && ended["resolution"]["kind"] == kind,
            &format!("the server ended the question another way: {ended}"),
        )?;
    }
    relay.set_cut(false);
    live(screen).await?;
    let told = screen
        .app
        .read_with(screen.cx, |app, cx| {
            app.inbox_pane.read(cx).status_notice.clone()
        })
        .map_err(|e| e.to_string())?
        .unwrap_or_default();
    for (item, how) in [(&stopped, "실행이 멈춰 닫힘"), (&cancelled, "취소됨")] {
        let wanted = format!("‘{}’ {how}", text(item, "title"));
        ensure(
            told.contains(&wanted),
            &format!("{wanted} was not told: {told}"),
        )?;
    }
    a_late_list_does_not_bring_back_an_ended_question(screen, before)
}

fn a_late_list_does_not_bring_back_an_ended_question(
    screen: &mut Screen<'_>,
    (items, metas): (
        Vec<crate::inbox_pane::InboxItemView>,
        std::collections::HashMap<String, crate::session_question_card::SessionQuestionMeta>,
    ),
) -> Result<(), String> {
    ensure(metas.len() == 2, "both questions had a card")?;
    let records = records(screen)?
        .into_iter()
        .map(serde_json::from_value)
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let left = screen
        .app
        .update(screen.cx, |app, cx| {
            let generation = app.backend.connection_generation();
            app.inbox_pane.update(cx, |pane, _| {
                pane.sync_connection(false, generation);
                pane.open_items = items;
                pane.set_question_metas(metas);
                let round = pane.sync_connection(true, generation)?;
                let read = InboxRecheck::Read {
                    records,
                    bots: Some(Vec::new()),
                };
                pane.finish_recheck(round, read)
                    .then(|| pane.open_items.len() + pane.question_metas.len())
            })
        })
        .map_err(|e| e.to_string())?;
    ensure(
        left == Some(0),
        &format!("an ended question is still open: {left:?}"),
    )
}

async fn question_in_conversation(screen: &mut Screen<'_>, open: bool) -> Result<(), String> {
    let (app, window) = (screen.app, screen.window);
    let label = format!("the question in the conversation can be answered: {open}");
    wait_for(screen.cx, &label, LIMIT, |cx| {
        draw_window(window, cx)?;
        app.read_with(cx, |app, cx| {
            app.has_live_answerable_thread_question(cx) == open
        })
        .map_err(|e| e.to_string())
    })
    .await
}

async fn question(screen: &mut Screen<'_>, title: &str) -> Result<Value, String> {
    let sid = screen.session(title)?;
    send_session_message(screen.base_url, &sid, "SCENARIO:CANCEL 확인할 질문")?;
    let deadline = Instant::now() + LIMIT;
    loop {
        let open = records(screen)?
            .into_iter()
            .find(|item| item["sessionId"] == sid.as_str() && item["status"] == "open");
        if let Some(open) = open {
            return Ok(open);
        }
        ensure(Instant::now() < deadline, "the question was not asked")?;
        screen.rest(SETTLE).await;
    }
}

async fn reconnecting_by_hand_reads_again(
    screen: &mut Screen<'_>,
    relay: &Relay,
    probe: &LayoutProbe,
) -> Result<(), String> {
    let id = "by-hand";
    let ended = "by-hand-ended";
    only(
        screen,
        &[
            (id, "직접 다시 연결할 요청"),
            (ended, "끊긴 뒤 승인된 요청"),
        ],
    )
    .await?;
    select(screen, id)?;
    relay.set_cut(true);
    pane(screen, "the recheck button is offered", |pane| {
        pane.connection.can_recheck()
    })
    .await?;
    press_recheck(screen, probe)?;
    screen.rest(FAILED_CHECK).await;
    pane(screen, "a failed check keeps the buttons off", |pane| {
        pane.actions_blocked() && pane.connection.can_recheck()
    })
    .await?;
    post(
        screen,
        &format!("/api/inbox/{ended}/resolve"),
        &json!({ "approved": true }),
    )?;
    relay.set_cut(false);
    select(screen, id)?;
    if offers_recheck(screen)? {
        press_recheck(screen, probe)?;
    }
    live(screen).await?;
    pane(screen, "the request approved meanwhile is told", |pane| {
        pane.status_notice
            .as_deref()
            .is_some_and(|told| told.contains("‘끊긴 뒤 승인된 요청’ 승인됨"))
    })
    .await?;
    ensure(sent(relay, ended) == 0, "an ended request was answered")?;
    ensure(
        sent(relay, id) == 0 && record(screen, id)?["status"] == "open",
        "reconnecting answered the request by itself",
    )?;
    let accepted = screen
        .app
        .update(screen.cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, _| {
                let item = pane.open_items.first().cloned();
                item.is_some_and(|item| pane.decide(&item, false) && !pane.decide(&item, false))
            })
        })
        .map_err(|e| e.to_string())?;
    ensure(
        accepted,
        "rejecting after the check was not accepted exactly once",
    )?;
    let saved = saved(screen, id).await?;
    ensure(
        saved["resolution"]["approved"] == false && sent(relay, id) == 1,
        &format!("rejecting was not saved once: {saved}"),
    )
}

async fn the_same_request_in_the_conversation_is_blocked_too(
    screen: &mut Screen<'_>,
    relay: &Relay,
) -> Result<(), String> {
    let id = "in-conversation";
    let sid = screen.session("확인함 요청이 있는 대화")?;
    only(screen, &[(id, "대화에서도 보이는 요청")]).await?;
    screen.sql(&format!(
        "UPDATE inbox_items SET session_id = '{sid}' WHERE id = '{id}';"
    ))?;
    screen.select(&sid).await?;
    screen.backend.refresh_snapshot();
    screen
        .cards(
            "the inbox request is in the conversation",
            |cards| matches!(cards, [card] if ready(card)),
        )
        .await?;
    relay.set_cut(true);
    screen
        .cards("the inbox request is blocked", |cards| {
            blocked_with(cards, "연결이 끊겼어요")
        })
        .await?;
    relay.set_cut(false);
    screen
        .cards(
            "the inbox request can be answered again",
            |cards| matches!(cards, [card] if ready(card)),
        )
        .await?;
    ensure(sent(relay, id) == 0, "the conversation sent an answer")?;
    only(screen, &[]).await
}

fn aim_at(screen: &mut Screen<'_>, url: &str, probe: Option<LayoutProbe>) -> Result<(), String> {
    screen
        .app
        .update(screen.cx, |app, cx| {
            app.args.url = Some(url.to_string());
            app.args.token = Some(HOST_TOKEN.to_string());
            app.args.no_autostart = true;
            app.inbox_pane
                .update(cx, |pane, _| pane.layout_probe = probe);
        })
        .map_err(|e| e.to_string())
}

async fn only(screen: &mut Screen<'_>, items: &[(&str, &str)]) -> Result<(), String> {
    screen.sql("UPDATE inbox_items SET status = 'dismissed' WHERE status = 'open';")?;
    for (id, title) in items {
        let now = chrono::Utc::now().to_rfc3339();
        screen.sql(&format!(
            "INSERT INTO inbox_items (id, kind, status, priority, notify, title, body, \
             project_id, attempts, created_at, updated_at) VALUES ('{id}', 'approval', 'open', \
             'high', 'needs_you', '{title}', '@@ -1 +1 @@\n-옛 줄\n+새 줄', '{project}', 1, \
             '{now}', '{now}');",
            project = screen.project_id,
        ))?;
    }
    screen
        .backend
        .ui_tx
        .try_send(BackendMsg::NavigateConfirm)
        .map_err(|e| e.to_string())?;
    screen.backend.refresh_snapshot();
    pane(screen, "only the wanted requests are listed", |pane| {
        !pane.actions_blocked()
            && pane.open_items.len() == items.len()
            && items
                .iter()
                .all(|(id, _)| pane.open_items.iter().any(|item| item.id == *id))
    })
    .await
}

fn select(screen: &mut Screen<'_>, id: &str) -> Result<(), String> {
    screen
        .app
        .update(screen.cx, |app, cx| {
            app.inbox_pane.update(cx, |pane, cx| {
                pane.selected_item_id = Some(id.to_string());
                cx.notify();
            });
        })
        .map_err(|e| e.to_string())
}

async fn pane(
    screen: &mut Screen<'_>,
    label: &str,
    wanted: impl Fn(&InboxPane) -> bool,
) -> Result<(), String> {
    let (app, window) = (screen.app, screen.window);
    wait_for(screen.cx, label, LIMIT, |cx| {
        draw_window(window, cx)?;
        app.read_with(cx, |app, cx| wanted(app.inbox_pane.read(cx)))
            .map_err(|e| e.to_string())
    })
    .await
}

async fn live(screen: &mut Screen<'_>) -> Result<(), String> {
    pane(screen, "the inbox was read again", |pane| {
        !pane.actions_blocked()
    })
    .await
}

fn offers_recheck(screen: &mut Screen<'_>) -> Result<bool, String> {
    screen
        .app
        .read_with(screen.cx, |app, cx| {
            app.inbox_pane.read(cx).connection.can_recheck()
        })
        .map_err(|e| e.to_string())
}

fn bounds(
    screen: &mut Screen<'_>,
    probe: &LayoutProbe,
    key: &'static str,
) -> Result<Bounds<gpui::Pixels>, String> {
    probe.lock().map_err(|e| e.to_string())?.remove(key);
    draw_window(screen.window, screen.cx)?;
    draw_window(screen.window, screen.cx)?;
    probe
        .lock()
        .map_err(|e| e.to_string())?
        .get(key)
        .copied()
        .ok_or_else(|| format!("{key} is not drawn"))
}

fn press_first_action(screen: &mut Screen<'_>, probe: &LayoutProbe) -> Result<(), String> {
    let actions = bounds(screen, probe, ACTIONS)?;
    let position = Point::new(actions.left() + px(FIRST_BUTTON_INSET), actions.center().y);
    press(screen, position)?;
    press(screen, position)
}

fn press_recheck(screen: &mut Screen<'_>, probe: &LayoutProbe) -> Result<(), String> {
    let position = bounds(screen, probe, RECHECK)?.center();
    press(screen, position)
}

fn press_everywhere(screen: &mut Screen<'_>, probe: &LayoutProbe) -> Result<(), String> {
    for row in 0..ROWS {
        for column in 0..COLUMNS {
            let card = bounds(screen, probe, CARD)?;
            let along = (f32::from(column) + 0.5) / f32::from(COLUMNS);
            let down = (f32::from(row) + 0.5) / f32::from(ROWS);
            press(
                screen,
                Point::new(
                    card.left() + card.size.width * along,
                    card.top() + card.size.height * down,
                ),
            )?;
        }
    }
    Ok(())
}

fn press(screen: &mut Screen<'_>, position: Point<gpui::Pixels>) -> Result<(), String> {
    screen
        .window
        .update(screen.cx, |_, window, cx| {
            let modifiers = Modifiers::default();
            window.dispatch_event(
                PlatformInput::MouseMove(MouseMoveEvent {
                    position,
                    pressed_button: None,
                    modifiers,
                }),
                cx,
            );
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
        })
        .map_err(|e| e.to_string())
}

fn sent(relay: &Relay, id: &str) -> usize {
    relay.posts(&format!("/api/inbox/{id}/")) + relay.posts("/api/inbox/dismiss")
}

fn post(screen: &Screen<'_>, path: &str, body: &Value) -> Result<(), String> {
    let (status, answer) = http_json(screen.base_url, "POST", path, HOST_TOKEN, Some(body));
    ensure(status == 200, &format!("{path} HTTP {status}: {answer}"))
}

fn records(screen: &Screen<'_>) -> Result<Vec<Value>, String> {
    let (status, items) = http_json(screen.base_url, "GET", "/api/inbox", HOST_TOKEN, None);
    items
        .as_array()
        .filter(|_| status == 200)
        .cloned()
        .ok_or_else(|| format!("GET /api/inbox HTTP {status}: {items}"))
}

fn record(screen: &Screen<'_>, id: &str) -> Result<Value, String> {
    records(screen)?
        .into_iter()
        .find(|item| item["id"] == id)
        .ok_or_else(|| format!("{id} is not on the server"))
}

async fn saved(screen: &mut Screen<'_>, id: &str) -> Result<Value, String> {
    let found = settled(screen, id).await?;
    ensure(
        found["status"] == "resolved",
        &format!("the answer was not saved: {found}"),
    )?;
    Ok(found)
}

async fn settled(screen: &mut Screen<'_>, id: &str) -> Result<Value, String> {
    let deadline = Instant::now() + LIMIT;
    loop {
        let found = record(screen, id)?;
        if found["status"] != "open" {
            return Ok(found);
        }
        ensure(Instant::now() < deadline, "the answer was not saved")?;
        screen.rest(SETTLE).await;
    }
}
