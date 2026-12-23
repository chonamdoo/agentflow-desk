use super::*;
use crate::backend::{BOT_SEND_OFFLINE_KO, BackendMsg};
use crate::bots_pane::READ_ONLY_SEND_NOTICE;
use crate::room_outbox::Action;
use desk_protocol::{CreateBotRequest, CreateRoomRequest, SendRoomMessageRequest};
use gpui::EntityInputHandler;

pub(super) const LIMIT: Duration = Duration::from_secs(10);
const NOTICE: &str = "bots-read-only-send-notice";
const DRAFT: &str = "보내지 못한 초안";
const OWNER_TEXT: &str = "소유자가 보낸 요청";
const OFFLINE_TEXT: &str = "끊긴 동안 쓴 초안";

#[derive(Default)]
struct Wire {
    cut: bool,
    closed: bool,
    sockets: Vec<TcpStream>,
    sent: Vec<Vec<u8>>,
    reroute: Option<(String, String)>,
}

struct HostRewrite {
    from: Vec<u8>,
    to: Vec<u8>,
    tail: Vec<u8>,
    head: Vec<u8>,
    upgraded: bool,
}

impl HostRewrite {
    fn new(from: &str, to: &str) -> Self {
        Self {
            from: format!("{from}\r\n").into_bytes(),
            to: format!("{to}\r\n").into_bytes(),
            tail: Vec::new(),
            head: Vec::new(),
            upgraded: false,
        }
    }

    fn push(&mut self, bytes: &[u8]) -> Vec<u8> {
        if self.upgraded {
            return bytes.to_vec();
        }
        self.tail.extend_from_slice(bytes);
        let mut out = Vec::new();
        while let Some(at) = self
            .tail
            .windows(self.from.len())
            .position(|window| window == self.from)
        {
            out.extend(self.tail.drain(..at));
            self.tail.drain(..self.from.len());
            out.extend_from_slice(&self.to);
        }
        let keep = (1..self.from.len())
            .rev()
            .find(|&len| self.tail.ends_with(&self.from[..len]))
            .unwrap_or(0);
        let ready = self.tail.len() - keep;
        out.extend(self.tail.drain(..ready));
        self.head.extend_from_slice(&out);
        if let Some(end) = self.head.windows(4).rposition(|w| w == b"\r\n\r\n") {
            self.upgraded = String::from_utf8_lossy(&self.head[..end])
                .to_ascii_lowercase()
                .contains("upgrade: websocket");
            self.head.drain(..end);
            if self.upgraded {
                out.append(&mut self.tail);
            }
        }
        out
    }

    fn check() -> Result<(), String> {
        let (from, to) = ("127.0.0.1:54321", "127.0.0.1:8080");
        let request = |host: &str, extra: &str| {
            format!("POST /a HTTP/1.1\r\nhost: {host}\r\n{extra}\r\n{{\"a\":1}}")
        };
        for extra in ["content-length: 7\r\n", "upgrade: websocket\r\n"] {
            let given = request(from, extra).into_bytes();
            for split in 0..=given.len() {
                let mut rewrite = Self::new(from, to);
                let mut got = rewrite.push(&given[..split]);
                got.extend(rewrite.push(&given[split..]));
                if got != request(to, extra).into_bytes() {
                    return Err(format!("relay lost the host when split at {split}"));
                }
            }
        }
        Ok(())
    }
}

pub(crate) struct Relay {
    pub(crate) url: String,
    address: String,
    wire: Arc<Mutex<Wire>>,
    accept: Option<std::thread::JoinHandle<()>>,
}

impl Drop for Relay {
    fn drop(&mut self) {
        self.wire.lock().expect("wire").closed = true;
        self.set_cut(true);
        if TcpStream::connect(&self.address).is_ok()
            && let Some(accept) = self.accept.take()
        {
            let _ = accept.join();
        }
    }
}

impl Relay {
    pub(crate) fn start(target: &str) -> Result<Self, String> {
        let target = target
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_owned();
        let listener = TcpListener::bind("127.0.0.1:0").map_err(|e| e.to_string())?;
        let address = listener
            .local_addr()
            .map_err(|e| e.to_string())?
            .to_string();
        let wire = Arc::new(Mutex::new(Wire::default()));
        let shared = Arc::clone(&wire);
        let relay = address.clone();
        let accept = std::thread::spawn(move || {
            for client in listener.incoming().flatten() {
                let (cut, closed) = {
                    let wire = shared.lock().expect("wire");
                    (wire.cut, wire.closed)
                };
                if closed {
                    return;
                }
                if cut {
                    continue;
                }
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
                    Some((Arc::clone(&shared), slot, HostRewrite::new(&relay, &target))),
                );
                Self::pump(server, client_out, None);
            }
        });
        Ok(Self {
            url: format!("http://{address}"),
            address,
            wire,
            accept: Some(accept),
        })
    }

    fn pump(
        mut from: TcpStream,
        mut to: TcpStream,
        mut log: Option<(Arc<Mutex<Wire>>, usize, HostRewrite)>,
    ) {
        std::thread::spawn(move || {
            let mut buf = vec![0u8; 65536];
            while let Ok(n) = from.read(&mut buf) {
                if n == 0 {
                    break;
                }
                let bytes = match &mut log {
                    Some((wire, slot, rewrite)) => {
                        let mut bytes = rewrite.push(&buf[..n]);
                        let mut wire = wire.lock().expect("wire");
                        if let Some((from, to)) = &wire.reroute
                            && let Some(at) = bytes
                                .windows(from.len())
                                .position(|window| window == from.as_bytes())
                        {
                            bytes.splice(at..at + from.len(), to.bytes());
                        }
                        wire.sent[*slot].extend_from_slice(&bytes);
                        bytes
                    }
                    None => buf[..n].to_vec(),
                };
                if to.write_all(&bytes).is_err() {
                    break;
                }
            }
            let _ = to.shutdown(std::net::Shutdown::Both);
            let _ = from.shutdown(std::net::Shutdown::Both);
        });
    }

    pub(crate) fn set_cut(&self, cut: bool) {
        let mut wire = self.wire.lock().expect("wire");
        wire.cut = cut;
        if cut {
            for socket in wire.sockets.drain(..) {
                let _ = socket.shutdown(std::net::Shutdown::Both);
            }
        }
    }

    pub(crate) fn answer_messages_from(&self, chats: Option<(&str, &str)>) {
        let request = |id: &str| format!("POST /api/sessions/{id}/messages ");
        let reroute = chats.map(|(sent_to, moved_to)| (request(sent_to), request(moved_to)));
        self.wire.lock().expect("wire").reroute = reroute;
    }

    pub(crate) fn posts(&self, path: &str) -> usize {
        self.requests(&format!("POST {path}"))
    }

    pub(crate) fn requests(&self, needle: &str) -> usize {
        let wire = self.wire.lock().expect("wire");
        wire.sent
            .iter()
            .map(|bytes| String::from_utf8_lossy(bytes).matches(needle).count())
            .sum()
    }
}

pub(super) fn connect(win: &LiveGpuiWindow, base_url: &str, token: &str) -> Result<(), String> {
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

pub(super) async fn open(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    target: BackendMsg,
) -> Result<(), String> {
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
        win.handle
            .update(cx, |_, window, cx| window.draw(cx).clear())
            .map_err(|e| e.to_string())?;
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

pub(super) async fn connected(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    want: bool,
) -> Result<(), String> {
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

fn expect_no_dispatch(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    what: &str,
    attempt: impl FnOnce(&mut gpui::Window, &mut App),
) -> Result<(), String> {
    let started = |cx: &App| win.app.read(cx).bots_pane.read(cx).sends_started();
    let (before, after) = win
        .handle
        .update(cx, |_, window, cx| {
            let before = started(cx);
            attempt(window, cx);
            (before, started(cx))
        })
        .map_err(|e| e.to_string())?;
    if before != (before.0, false) || after != before {
        return Err(format!(
            "{what} started a send while locked: {before:?} -> {after:?}"
        ));
    }
    Ok(())
}

fn press_enter(window: &mut gpui::Window, cx: &mut App) {
    window.dispatch_keystroke(Keystroke::parse("enter").expect("enter"), cx);
}

pub(super) async fn sent(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
    before: u64,
) -> Result<(), String> {
    let mut seen = String::new();
    wait_for_condition(cx, LIMIT, "owner send finished", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let (prompts, sending) = pane.sends_started();
                let room_error = pane
                    .active_room_id()
                    .and_then(|id| pane.room_delivery_error(id));
                seen = format!(
                    "prompts={prompts} sending={sending} error={:?} room_error={room_error:?}",
                    pane.error_message()
                );
                !sending
                    && (pane.active_room_id().is_some() || prompts == before + 1)
                    && pane.error_message().is_none()
                    && room_error.is_none()
            })
            .map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| format!("{e}: {seen}"))
}

pub(super) fn sends_started(
    cx: &mut AsyncApp,
    win: &LiveGpuiWindow,
) -> Result<(u64, bool), String> {
    win.app
        .read_with(cx, |app, cx| app.bots_pane.read(cx).sends_started())
        .map_err(|e| e.to_string())
}

fn send_text(cx: &mut AsyncApp, win: &LiveGpuiWindow, text: &str) -> Result<(), String> {
    win.handle
        .update(cx, |_, window, cx| {
            win.app.update(cx, |app, cx| {
                app.bots_pane.update(cx, |pane, cx| {
                    pane.focus_handle.focus(window);
                    pane.replace_text_in_range(None, text, window, cx);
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
    let helper = create_bot("read-only-helper")?;
    let partner = create_bot("read-only-partner")?;
    let create_room = |name: &str| {
        runtime
            .block_on(owner.create_room(&CreateRoomRequest {
                room_id: None,
                name: name.to_owned(),
                mode: "pipeline".to_owned(),
                coordinator_bot_id: Some(helper.clone()),
                member_bot_ids: vec![helper.clone(), partner.clone()],
                max_hops: Some(2),
                starter_prompt: None,
            }))
            .map(|room| room.room_id)
            .map_err(|e| e.to_string())
    };
    let room = create_room("read-only-room")?;
    let offline_room = create_room("offline-room")?;
    let bot_texts = || {
        runtime
            .block_on(owner.list_bot_messages_page(&helper, None, None, 40))
            .map(|page| {
                page.messages
                    .into_iter()
                    .map(|m| m.content)
                    .collect::<Vec<_>>()
            })
            .map_err(|e| e.to_string())
    };
    let room_texts = |room: &str| {
        runtime
            .block_on(owner.list_room_messages_page(room, None, 40))
            .map(|page| {
                page.messages
                    .into_iter()
                    .map(|m| m.content)
                    .collect::<Vec<_>>()
            })
            .map_err(|e| e.to_string())
    };
    HostRewrite::check()?;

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
    send_text(cx, &win, DRAFT)?;
    expect_locked(cx, &win, &probe, "bot").await?;
    let bot_path = format!("/api/bots/{helper}/");
    expect_posts(&bot_path, 1)?;
    refreshed(cx, &win).await?;
    expect_locked(cx, &win, &probe, "bot after refresh").await?;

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

    expect_no_dispatch(cx, &win, "bot Enter", press_enter)?;
    expect_no_dispatch(cx, &win, "bot retry", |_, cx| {
        win.app.update(cx, |app, cx| {
            app.bots_pane
                .update(cx, |pane, cx| pane.retry_bot_working_turn(&helper, cx));
        });
    })?;
    expect_locked(cx, &win, &probe, "bot after another Enter and retry").await?;
    if !bot_texts()?.is_empty() {
        return Err(format!("read-only sends stored {:?}", bot_texts()?));
    }

    connect(&win, &relay.url, owner_token)?;
    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;
    let before = sends_started(cx, &win)?.0;
    send_text(cx, &win, OWNER_TEXT)?;
    sent(cx, &win, before).await?;
    expect_posts(&bot_path, 2)?;

    connect(&win, &relay.url, readonly_token)?;
    open(cx, &win, BackendMsg::SelectRoom(room.clone())).await?;
    send_text(cx, &win, DRAFT)?;
    expect_locked(cx, &win, &probe, "room").await?;
    let room_path = format!("/api/rooms/{room}/messages");
    expect_posts(&room_path, 1)?;
    expect_no_dispatch(cx, &win, "room Enter", press_enter)?;
    expect_no_dispatch(cx, &win, "room send", |_, cx| {
        win.app.update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, _| {
                let request = SendRoomMessageRequest {
                    content: DRAFT.to_owned(),
                    ..Default::default()
                };
                pane.submit_room_action(room.clone(), Action::Send(request, Vec::new()));
            });
        });
    })?;
    expect_locked(cx, &win, &probe, "room after another Enter and send").await?;
    if !room_texts(&room)?.is_empty() {
        return Err(format!("read-only sends stored {:?}", room_texts(&room)?));
    }

    connect(&win, &relay.url, owner_token)?;
    open(cx, &win, BackendMsg::SelectRoom(room.clone())).await?;
    let before = sends_started(cx, &win)?.0;
    send_text(cx, &win, OWNER_TEXT)?;
    sent(cx, &win, before).await?;
    expect_posts(&room_path, 2)?;

    open(cx, &win, BackendMsg::SelectBot(helper.clone())).await?;
    relay.set_cut(true);
    send_text(cx, &win, OFFLINE_TEXT)?;
    let mut seen = (None, String::new());
    wait_for_condition(cx, LIMIT, "bot send failure", |cx| {
        seen = win
            .app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let error = pane.error_message().map(str::to_owned);
                (error, pane.composer.text().to_owned())
            })
            .map_err(|e| e.to_string())?;
        Ok(seen.0.is_some())
    })
    .await?;
    if seen
        != (
            Some(BOT_SEND_OFFLINE_KO.to_owned()),
            OFFLINE_TEXT.to_owned(),
        )
    {
        return Err(format!("bot transport failure leaves {seen:?}"));
    }
    relay.set_cut(false);
    connected(cx, &win, true).await?;

    open(cx, &win, BackendMsg::SelectRoom(offline_room.clone())).await?;
    relay.set_cut(true);
    send_text(cx, &win, OFFLINE_TEXT)?;
    let mut seen = (None, None);
    wait_for_condition(cx, LIMIT, "room send failure", |cx| {
        seen = win
            .app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                let kept = pane.pending_room_request(&offline_room);
                (
                    pane.room_delivery_error(&offline_room).map(str::to_owned),
                    kept.map(|saved| saved.label.clone()),
                )
            })
            .map_err(|e| e.to_string())?;
        Ok(seen.0.is_some())
    })
    .await?;
    if seen.0.as_deref() != Some(BOT_SEND_OFFLINE_KO)
        || !seen
            .1
            .as_ref()
            .is_some_and(|kept| kept.contains(OFFLINE_TEXT))
    {
        return Err(format!("room transport failure leaves {seen:?}"));
    }
    win.app
        .update(cx, |app, cx| {
            app.bots_pane.update(cx, |pane, _| {
                if let Some(id) = pane
                    .pending_room_request(&offline_room)
                    .map(|saved| saved.id.clone())
                {
                    pane.submit_room_action(offline_room.clone(), Action::Discard(id));
                }
            });
        })
        .map_err(|e| e.to_string())?;
    wait_for_condition(cx, LIMIT, "saved room request discarded", |cx| {
        win.app
            .read_with(cx, |app, cx| {
                let pane = app.bots_pane.read(cx);
                pane.pending_room_request(&offline_room).is_none()
            })
            .map_err(|e| e.to_string())
    })
    .await?;

    expect_posts(&bot_path, 2)?;
    expect_posts(&room_path, 2)?;
    expect_posts(&format!("/api/rooms/{offline_room}/messages"), 0)?;
    let (bot_texts, room_texts) = (bot_texts()?, room_texts(&room)?);
    for (place, texts) in [("bot", bot_texts), ("room", room_texts)] {
        if texts.iter().filter(|text| *text == OWNER_TEXT).count() != 1
            || texts.iter().any(|text| text.contains(DRAFT))
        {
            return Err(format!("{place} history is {texts:?}"));
        }
    }

    win.handle
        .update(cx, |_, window, _| window.remove_window())
        .map_err(|e| e.to_string())?;
    println!("GPUI_READ_ONLY_SEND_REASON_PASS {READ_ONLY_SEND_NOTICE}");
    Ok(())
}
