use super::read_only_send::{LIMIT, connect, open, sends_started, sent};
use super::*;
use crate::backend::BackendMsg;
use crate::bots_pane::BotsPane;
use crate::thread_pane::dictation::{self, Action, DictationHost, Session};
use desk_protocol::{CreateBotRequest, CreateRoomRequest};
use gpui::Context;

const SENT: &str = "말로 보낸 요청";
const DRAFT: &str = "말로 적은 초안";
const BUSY: &str = "승인하는 동안 말한 초안";
const LATE: &str = "다른 봇에게 가면 안 되는 말";
const HELPER: &str = r#"
read -r word && [ "$word" = "start" ] || exit 1
echo '{"ready":true}'
echo '{"level":60}'
read -r word && [ "$word" = "stop" ] || exit 1
sleep "$2"
printf '{"text":"%s"}\n' "$1"
"#;

fn spoken(text: &str, delay: &str) -> std::process::Command {
    let mut helper = std::process::Command::new("/bin/sh");
    helper.args(["-c", HELPER, "helper", text, delay]);
    helper
}

fn with_pane<R>(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    act: impl FnOnce(&mut BotsPane, &mut Context<BotsPane>) -> R,
) -> Result<R, String> {
    win.app
        .update(cx, |app, cx| app.bots_pane.update(cx, act))
        .map_err(|e| e.to_string())
}

async fn speak(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    text: &str,
    delay: &str,
    finish: Action,
) -> Result<(), String> {
    record(cx, win, text, delay).await?;
    with_pane(cx, win, |pane, cx| dictation::dictate(pane, finish, cx))
}

async fn record(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    text: &str,
    delay: &str,
) -> Result<(), String> {
    let mut helper = spoken(text, delay);
    win.handle
        .update(cx, |_, _, cx| {
            let pane = win.app.read(cx).bots_pane.clone();
            pane.update(cx, |pane, cx| {
                if !pane.voice_ready() {
                    return Err("the microphone is not offered here".to_owned());
                }
                dictation::start_with(pane, &mut helper, cx).map_err(|e| e.to_string())
            })
        })
        .map_err(|e| e.to_string())??;
    wait_for_condition(cx, LIMIT, "recording", |cx| {
        with_pane(cx, win, |pane, _| {
            pane.voice().is_some_and(Session::is_recording)
        })
    })
    .await?;
    win.handle
        .update(cx, |_, window, cx| window.draw(cx).clear())
        .map_err(|e| e.to_string())
}

async fn drafted(cx: &mut AsyncApp, win: &LiveGpuiWindow, want: &str) -> Result<(), String> {
    let mut seen = String::new();
    wait_for_condition(cx, LIMIT, "spoken draft", |cx| {
        with_pane(cx, win, |pane, _| {
            seen = format!(
                "{:?} error={:?}",
                pane.composer.text(),
                pane.error_message()
            );
            pane.voice().is_none() && pane.composer.text() == want
        })
    })
    .await
    .map_err(|e| format!("{e}: {seen}"))
}

pub(super) async fn run(
    cx: &mut AsyncApp,
    runtime: &Arc<tokio::runtime::Runtime>,
    base_url: &str,
    owner_token: &str,
    client_home: &Path,
) -> Result<(), String> {
    let client = || {
        DeskConfig::new(base_url, owner_token)
            .and_then(DeskClient::new)
            .map_err(|e| e.to_string())
    };
    let owner = client()?;
    let create_bot = |slug: &str| {
        runtime
            .block_on(owner.create_bot(&CreateBotRequest {
                slug: slug.to_owned(),
                display_name: slug.to_owned(),
                kind: "worker".to_owned(),
                role: "engineer".to_owned(),
                autonomy_level: 1,
                write_mode: Some("read_only".to_owned()),
                ..Default::default()
            }))
            .map(|bot| bot.bot_id)
            .map_err(|e| e.to_string())
    };
    let first = create_bot("voice-first")?;
    let second = create_bot("voice-second")?;
    let room = runtime
        .block_on(owner.create_room(&CreateRoomRequest {
            room_id: None,
            name: "voice-room".to_owned(),
            mode: "pipeline".to_owned(),
            coordinator_bot_id: Some(first.clone()),
            member_bot_ids: vec![first.clone(), second.clone()],
            max_hops: Some(2),
            starter_prompt: None,
        }))
        .map(|room| room.room_id)
        .map_err(|e| e.to_string())?;
    let window_client = client()?;
    let win = cx
        .update(|cx| LiveGpuiWindow::open(cx, runtime, window_client, client_home, 1280.0, 800.0))
        .map_err(|e| e.to_string())??;
    connect(&win, base_url, owner_token)?;

    open(cx, &win, BackendMsg::SelectBot(first.clone())).await?;
    let card_left_open = win
        .handle
        .update(cx, |_, _, cx| {
            let pane = win.app.read(cx).bots_pane.clone();
            pane.update(cx, |pane, cx| {
                pane.context_panel_for = Some(first.clone());
                dictation::start_with(pane, &mut spoken(LATE, "0"), cx)
                    .map_err(|e| e.to_string())?;
                let left_open = pane.context_panel_for.is_some();
                dictation::dictate(pane, Action::Cancel, cx);
                Ok::<_, String>(left_open)
            })
        })
        .map_err(|e| e.to_string())??;
    if card_left_open {
        return Err("starting dictation left the context usage card open".to_owned());
    }
    let before = sends_started(cx, &win)?.0;
    speak(cx, &win, SENT, "0", Action::Send).await?;
    sent(cx, &win, before).await?;
    let stored = runtime
        .block_on(owner.list_bot_messages_page(&first, None, None, 40))
        .map_err(|e| e.to_string())?
        .messages
        .into_iter()
        .filter(|message| message.content == SENT)
        .count();
    if stored != 1 {
        return Err(format!("the spoken request was stored {stored} times"));
    }

    open(cx, &win, BackendMsg::SelectBot(second.clone())).await?;
    speak(cx, &win, LATE, "1", Action::Draft).await?;
    open(cx, &win, BackendMsg::SelectRoom(room.clone())).await?;
    let dropped = with_pane(cx, &win, |pane, _| pane.voice().is_none())?;
    if !dropped {
        return Err("changing the place kept the microphone open".to_owned());
    }
    speak(cx, &win, DRAFT, "0", Action::Draft).await?;
    drafted(cx, &win, DRAFT).await?;
    with_pane(cx, &win, |pane, _| pane.composer.clear())?;
    open(cx, &win, BackendMsg::SelectBot(second.clone())).await?;
    drafted(cx, &win, "").await?;
    record(cx, &win, BUSY, "1").await?;
    with_pane(cx, &win, |pane, cx| {
        pane.set_busy(true, cx);
        dictation::dictate(pane, Action::Draft, cx);
    })?;
    drafted(cx, &win, BUSY).await?;
    with_pane(cx, &win, |pane, cx| {
        pane.set_busy(false, cx);
        pane.composer.clear();
    })?;
    record(cx, &win, LATE, "1").await?;
    with_pane(cx, &win, |pane, cx| {
        dictation::dictate(pane, Action::Send, cx);
        pane.set_estop(true, cx);
    })?;
    if with_pane(cx, &win, |pane, _| pane.voice().is_some())? {
        return Err("stopping every bot kept the microphone open".to_owned());
    }
    with_pane(cx, &win, |pane, cx| pane.set_estop(false, cx))?;
    drafted(cx, &win, "").await?;
    record(cx, &win, LATE, "1").await?;
    with_pane(cx, &win, |pane, cx| {
        dictation::dictate(pane, Action::Send, cx);
        pane.pause_target = Some(second.clone());
        cx.notify();
    })?;
    if with_pane(cx, &win, |pane, _| pane.voice().is_some())? {
        return Err("the stop bot question kept the microphone open".to_owned());
    }
    with_pane(cx, &win, |pane, cx| {
        pane.pause_target = None;
        cx.notify();
    })?;
    drafted(cx, &win, "").await?;
    record(cx, &win, LATE, "1").await?;
    win.handle
        .update(cx, |_, window, cx| {
            let pane = win.app.read(cx).bots_pane.clone();
            pane.update(cx, |pane, cx| {
                let bot = pane.active_bot().cloned().ok_or("no bot on screen")?;
                dictation::dictate(pane, Action::Send, cx);
                pane.edit_profile(&bot, window, cx);
                Ok::<_, String>(())
            })
        })
        .map_err(|e| e.to_string())??;
    if with_pane(cx, &win, |pane, _| pane.voice().is_some())? {
        return Err("editing the bot picture kept the microphone open".to_owned());
    }

    win.handle
        .update(cx, |_, window, _| window.remove_window())
        .map_err(|e| e.to_string())?;
    println!("GPUI_BOT_VOICE_PASS bot and room");
    Ok(())
}
