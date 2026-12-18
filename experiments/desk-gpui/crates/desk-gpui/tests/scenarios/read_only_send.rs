use super::*;
use crate::backend::BackendMsg;
use crate::bots_pane::READ_ONLY_SEND_NOTICE;
use desk_protocol::{CreateBotRequest, CreateRoomRequest};
use gpui::EntityInputHandler;

const LIMIT: Duration = Duration::from_secs(10);
const NOTICE: &str = "bots-read-only-send-notice";
const DRAFT: &str = "보내지 못한 초안";

fn connect(win: &LiveGpuiWindow, base_url: &str, token: &str) -> Result<(), String> {
    let config = DeskConfig::new(base_url, token).map_err(|e| e.to_string())?;
    win.backend
        .connect_client(DeskClient::new(config).map_err(|e| e.to_string())?);
    win.backend
        .ui_tx
        .try_send(BackendMsg::ServerReady {
            generation: win.backend.connection_generation(),
            auto_discovered: false,
            connection_mode: ConnectionMode::Local {
                is_standalone: true,
                identity: None,
            },
            initial_host_mode: Some(HostMode::Normal),
        })
        .map_err(|e| e.to_string())
}

async fn open(cx: &mut AsyncApp, win: &LiveGpuiWindow, target: BackendMsg) -> Result<(), String> {
    let room = matches!(target, BackendMsg::SelectRoom(_));
    win.backend
        .ui_tx
        .try_send(target)
        .map_err(|e| e.to_string())?;
    wait_for_condition(cx, LIMIT, "composer ready", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                app.center_mode == CenterMode::Bots
                    && pane.active_room_id().is_some() == room
                    && !pane.is_input_disabled()
            })
            .map_err(|e| e.to_string())
    })
    .await
}

fn send_draft(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    win.handle
        .update(cx, |_, window, cx| {
            win.app.update(cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    pane.focus_handle.focus(window);
                    pane.replace_text_in_range(None, DRAFT, window, cx);
                });
            });
            window.draw(cx).clear();
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
        })
        .map_err(|e| e.to_string())
}

async fn expect_locked(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    probe: &crate::bots_pane::LayoutProbe,
    target: &str,
) -> Result<(), String> {
    let mut seen = String::new();
    wait_for_condition(cx, LIMIT, "read-only composer reason", |cx| {
        probe.lock().expect("probe").clear();
        win.handle
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .map_err(|e| e.to_string())?;
        let drawn = probe
            .lock()
            .expect("probe")
            .get(NOTICE)
            .is_some_and(|bounds| f32::from(bounds.size.height) > 10.0);
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                seen = format!(
                    "drawn={drawn} disabled={} draft={:?} error={:?}",
                    pane.is_input_disabled(),
                    pane.composer.text(),
                    pane.error_message()
                );
                drawn
                    && pane.is_input_disabled()
                    && pane.composer.text() == DRAFT
                    && pane.error_message().is_none()
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("{target}: {e}: {seen}"))
}

pub(super) async fn run(
    cx: &mut AsyncApp,
    runtime: &Arc<tokio::runtime::Runtime>,
    base_url: &str,
    owner_token: &str,
    readonly_token: &str,
    client_home: &Path,
) -> Result<(), String> {
    let client = |token: &str| {
        DeskConfig::new(base_url, token)
            .and_then(DeskClient::new)
            .map_err(|e| e.to_string())
    };
    let owner = client(owner_token)?;
    let helper = runtime
        .block_on(owner.create_bot(&CreateBotRequest {
            slug: "read-only-helper".to_owned(),
            display_name: "read-only-helper".to_owned(),
            kind: "worker".to_owned(),
            role: "engineer".to_owned(),
            autonomy_level: 1,
            write_mode: Some("read_only".to_owned()),
            ..Default::default()
        }))
        .map_err(|e| e.to_string())?
        .bot_id;
    let room = runtime
        .block_on(owner.create_room(&CreateRoomRequest {
            room_id: None,
            name: "read-only-room".to_owned(),
            mode: "pipeline".to_owned(),
            coordinator_bot_id: Some(helper.clone()),
            member_bot_ids: vec![helper.clone(), APPROVAL_BOT_ID.to_owned()],
            max_hops: Some(2),
            starter_prompt: None,
        }))
        .map_err(|e| e.to_string())?
        .room_id;

    let first = client(readonly_token)?;
    let win = cx
        .update(|cx| LiveGpuiWindow::open(cx, runtime, first, client_home, 1280.0, 800.0))
        .map_err(|e| e.to_string())??;
    let probe = crate::bots_pane::LayoutProbe::default();
    win.app
        .update(cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, _| pane.layout_probe = Some(probe.clone()));
        })
        .map_err(|e| e.to_string())?;

    connect(&win, base_url, readonly_token)?;
    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;
    send_draft(cx, &win)?;
    expect_locked(cx, &win, &probe, "bot").await?;
    win.backend.refresh_bots();
    cx.background_executor()
        .timer(Duration::from_millis(600))
        .await;
    expect_locked(cx, &win, &probe, "bot after refresh").await?;

    connect(&win, base_url, owner_token)?;
    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;

    connect(&win, base_url, readonly_token)?;
    open(cx, &win, BackendMsg::SelectRoom(room)).await?;
    send_draft(cx, &win)?;
    expect_locked(cx, &win, &probe, "room").await?;

    let stored = runtime
        .block_on(owner.list_bot_messages_page(&helper, None, None, 40))
        .map_err(|e| e.to_string())?
        .messages
        .len();
    if stored != 0 {
        return Err(format!("read-only send stored {stored} messages"));
    }
    win.handle
        .update(cx, |_, window, _| window.remove_window())
        .map_err(|e| e.to_string())?;
    println!("GPUI_READ_ONLY_SEND_REASON_PASS {READ_ONLY_SEND_NOTICE}");
    Ok(())
}
