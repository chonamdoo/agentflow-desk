use super::*;
use crate::backend::{BOT_SEND_OFFLINE_KO, BackendMsg};
use crate::bots_pane::READ_ONLY_SEND_NOTICE;
use crate::room_outbox::Action;
use desk_protocol::{CreateBotRequest, CreateRoomRequest, SendRoomMessageRequest};
use gpui::EntityInputHandler;

const LIMIT: Duration = Duration::from_secs(10);
const NOTICE: &str = "bots-read-only-send-notice";
const DRAFT: &str = "보내지 못한 초안";

#[derive(Default)]
struct Wire {
    cut: bool,
    sockets: Vec<TcpStream>,
    sent: Vec<Vec<u8>>,
}

struct Relay {
    url: String,
    wire: Arc<Mutex<Wire>>,
}

impl Relay {
    fn start(target: &str) -> Result<Self, String> {
        let target = target.trim_start_matches("http://").to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let address = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        if address.len() != target.len() {
            return Err("relay and server addresses differ in length".to_owned());
        }
        let hosts = (address.clone().into_bytes(), target.clone().into_bytes());
        let wire = Arc::new(Mutex::new(Wire::default()));
        let shared = Arc::clone(&wire);
        std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let Ok(server) = TcpStream::connect(&target) else {
                    continue;
                };
                let (Ok(client_out), Ok(server_out)) = (client.try_clone(), server.try_clone())
                else {
                    continue;
                };
                let slot = {
                    let mut wire = shared.lock().expect("wire");
                    if wire.cut {
                        continue;
                    }
                    wire.sockets
                        .extend(client.try_clone().into_iter().chain(server.try_clone()));
                    wire.sent.push(Vec::new());
                    wire.sent.len() - 1
                };
                Self::pump(
                    client,
                    server_out,
                    Some((Arc::clone(&shared), slot, hosts.clone())),
                );
                Self::pump(server, client_out, None);
            }
        });
        Ok(Self {
            url: format!("http://{address}"),
            wire,
        })
    }

    fn pump(
        mut from: TcpStream,
        mut to: TcpStream,
        log: Option<(Arc<Mutex<Wire>>, usize, (Vec<u8>, Vec<u8>))>,
    ) {
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                if let Some((wire, slot, (relay, server))) = &log {
                    while let Some(at) = buf[..n].windows(relay.len()).position(|w| w == relay) {
                        buf[at..at + relay.len()].copy_from_slice(server);
                    }
                    wire.lock().expect("wire").sent[*slot].extend_from_slice(&buf[..n]);
                }
                if to.write_all(&buf[..n]).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(std::net::Shutdown::Both);
            let _ = from.shutdown(std::net::Shutdown::Both);
        });
    }

    fn set_cut(&self, cut: bool) {
        let mut wire = self.wire.lock().expect("wire");
        wire.cut = cut;
        if cut {
            for socket in wire.sockets.drain(..) {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    fn posts(&self, path: &str) -> usize {
        let needle = format!("POST {path}");
        let wire = self.wire.lock().expect("wire");
        wire.sent
            .iter()
            .map(|bytes| String::from_utf8_lossy(bytes).matches(&needle).count())
            .sum()
    }
}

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
    let (room, id) = match &target {
        BackendMsg::SelectRoom(id) => (true, id.clone()),
        BackendMsg::SelectBot(id) => (false, id.clone()),
        _ => return Err("open needs a bot or a room".to_owned()),
    };
    win.backend
        .ui_tx
        .try_send(target)
        .map_err(|e| e.to_string())?;
    let mut seen = String::new();
    wait_for_condition(cx, LIMIT, "composer ready", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let selected = if room {
                    pane.active_room_id() == Some(id.as_str())
                } else {
                    pane.active_room_id().is_none() && pane.selected_bot_id() == Some(id.as_str())
                };
                seen = format!(
                    "mode={:?} selected={selected} disabled={} connected={} error={:?}",
                    app.center_mode,
                    pane.is_input_disabled(),
                    app.surface_state.connection.connected,
                    pane.error_message()
                );
                app.center_mode == CenterMode::Bots && selected && !pane.is_input_disabled()
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("open {id}: {e}: {seen}"))
}

async fn refreshed(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    let stamp = |cx: &mut AsyncApp| {
        win.app
            .read_with(cx, |app, _| app.bot_roster_snapshot_at)
            .map_err(|e| e.to_string())
    };
    let before = stamp(cx)?;
    win.backend.refresh_bots();
    wait_for_condition(cx, LIMIT, "bot list refresh applied", |cx| {
        Ok(stamp(cx)? > before)
    })
    .await
}

async fn connected(cx: &mut AsyncApp, win: &LiveGpuiWindow, want: bool) -> Result<(), String> {
    wait_for_condition(
        cx,
        Duration::from_secs(30),
        &format!("app connected={want}"),
        |cx| {
            win.handle
                .update(cx, |_, window, cx| window.draw(cx).clear())
                .map_err(|e| e.to_string())?;
            win.app
                .read_with(cx, |app, _| app.surface_state.connection.connected == want)
                .map_err(|e| e.to_string())
        },
    )
    .await
}

fn press_enter(cx: &mut AsyncApp, win: &LiveGpuiWindow) -> Result<(), String> {
    win.handle
        .update(cx, |_, window, cx| {
            window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
        })
        .map_err(|e| e.to_string())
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
                let room_error = pane
                    .active_room_id()
                    .and_then(|id| pane.room_delivery_error(id));
                seen = format!(
                    "drawn={drawn} disabled={} draft={:?} error={:?} room_error={room_error:?}",
                    pane.is_input_disabled(),
                    pane.composer.text(),
                    pane.error_message()
                );
                drawn
                    && pane.is_input_disabled()
                    && pane.composer.text() == DRAFT
                    && pane.error_message().is_none()
                    && room_error.is_none()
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

    let relay = Relay::start(base_url)?;
    let first = DeskConfig::new(&relay.url, readonly_token)
        .and_then(DeskClient::new)
        .map_err(|e| e.to_string())?;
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
    let expect_posts = |path: &str, want: usize| match relay.posts(path) {
        seen if seen == want => Ok(()),
        seen => Err(format!("{seen} requests reached POST {path}, want {want}")),
    };

    connect(&win, &relay.url, readonly_token)?;
    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;
    send_draft(cx, &win)?;
    expect_locked(cx, &win, &probe, "bot").await?;
    let bot_path = format!("/api/bots/{helper}/");
    expect_posts(&bot_path, 1)?;
    refreshed(cx, &win).await?;
    expect_locked(cx, &win, &probe, "bot after refresh").await?;

    press_enter(cx, &win)?;
    win.app
        .update(cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, cx| pane.retry_bot_working_turn(&helper, cx));
        })
        .map_err(|e| e.to_string())?;
    refreshed(cx, &win).await?;
    expect_posts(&bot_path, 1)?;
    expect_locked(cx, &win, &probe, "bot after another Enter and retry").await?;

    let generation = win.backend.connection_generation();
    relay.set_cut(true);
    connected(cx, &win, false).await?;
    let hidden = win
        .app
        .read_with(cx, |app, cx| {
            let pane = app.bots_pane.read(cx);
            pane.read_only_send_reason().is_none() && pane.is_input_disabled()
        })
        .map_err(|e| e.to_string())?;
    if !hidden {
        return Err("the read-only reason hides the disconnected state".to_owned());
    }
    relay.set_cut(false);
    connected(cx, &win, true).await?;
    if win.backend.connection_generation() != generation {
        return Err("the socket drop changed the connection generation".to_owned());
    }
    expect_locked(cx, &win, &probe, "bot after reconnect").await?;

    connect(&win, &relay.url, owner_token)?;
    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;

    connect(&win, &relay.url, readonly_token)?;
    open(cx, &win, BackendMsg::SelectRoom(room.clone())).await?;
    send_draft(cx, &win)?;
    expect_locked(cx, &win, &probe, "room").await?;
    let room_path = format!("/api/rooms/{room}/messages");
    expect_posts(&room_path, 1)?;
    press_enter(cx, &win)?;
    win.app
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, _| {
                let request = SendRoomMessageRequest {
                    content: DRAFT.to_owned(),
                    ..Default::default()
                };
                pane.submit_room_action(room.clone(), Action::Send(request, Vec::new()));
            });
        })
        .map_err(|e| e.to_string())?;
    refreshed(cx, &win).await?;
    expect_posts(&room_path, 1)?;
    expect_locked(cx, &win, &probe, "room after another Enter and send").await?;

    let stored = runtime
        .block_on(owner.list_bot_messages_page(&helper, None, None, 40))
        .map_err(|e| e.to_string())?
        .messages
        .len();
    let in_room = runtime
        .block_on(owner.list_room_messages_page(&room, None, 40))
        .map_err(|e| e.to_string())?
        .messages
        .len();
    if (stored, in_room) != (0, 0) {
        return Err(format!(
            "read-only sends stored {stored} bot and {in_room} room messages"
        ));
    }

    connect(&win, &relay.url, owner_token)?;
    open(cx, &win, BackendMsg::SelectRoom(room.clone())).await?;
    relay.set_cut(true);
    send_draft(cx, &win)?;
    let mut shown = None;
    wait_for_condition(cx, LIMIT, "room send failure", |cx| {
        shown = win
            .app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                pane.room_delivery_error(&room).map(str::to_owned)
            })
            .map_err(|e| e.to_string())?;
        Ok(shown.is_some())
    })
    .await?;
    if shown.as_deref() != Some(BOT_SEND_OFFLINE_KO) {
        return Err(format!("room transport failure shows {shown:?}"));
    }
    expect_posts(&room_path, 1)?;

    win.app
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, _| {
                if let Some(id) = pane
                    .pending_room_request(&room)
                    .map(|saved| saved.id.clone())
                {
                    pane.submit_room_action(room.clone(), Action::Discard(id));
                }
            });
        })
        .map_err(|e| e.to_string())?;
    wait_for_condition(cx, LIMIT, "saved room request discarded", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                pane.pending_room_request(&room).is_none()
            })
            .map_err(|e| e.to_string())
    })
    .await?;

    win.handle
        .update(cx, |_, window, _| window.remove_window())
        .map_err(|e| e.to_string())?;
    println!("GPUI_READ_ONLY_SEND_REASON_PASS {READ_ONLY_SEND_NOTICE}");
    Ok(())
}
