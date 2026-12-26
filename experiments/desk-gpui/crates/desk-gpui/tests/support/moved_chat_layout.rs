use super::*;
use crate::backend::{BackendController, BackendMsg, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::moved_chat::OPEN_ID;
use crate::{CenterMode, DeskApp};
use clap::Parser;
use desk_protocol::{ConnectionState, DeskClient, DeskConfig, DeskState, Snapshot};
use serde_json::json;

type Sent = Arc<Mutex<Option<Arc<SendIntent>>>>;

fn list(pane: &mut ThreadPane, server: &str, ids: &[&str]) {
    pane.note_listed(Some(&Arc::from(server)), Some(ids.iter().copied()));
}

fn open(pane: &mut ThreadPane, id: &str) {
    pane.begin_session_load(id);
    pane.displayed_session_id = Some(id.into());
    pane.session_status = "idle".into();
}

fn send(pane: &mut ThreadPane, sent: &Sent, text: &str, cx: &mut gpui::Context<ThreadPane>) -> u64 {
    pane.composer.clear();
    pane.composer.replace_text_in_range(None, text);
    pane.trigger_send(cx);
    sent.lock().unwrap().take().expect("one send").id
}

pub(super) fn measure(window: &mut Window, cx: &mut App) {
    for theme in [ThemeMode::Light, ThemeMode::Dark] {
        for (width, height) in [
            (360.0, 640.0),
            (640.0, 718.0),
            (780.0, 640.0),
            (1280.0, 800.0),
        ] {
            measure_at(theme, width, height, window, cx);
        }
    }
    follow_the_card(window, cx);
    switch_computers(window, cx);
}

fn new_pane(theme: ThemeMode, sent: &Sent, cx: &mut App) -> (Entity<ThreadPane>, ProbeMap) {
    let probe = new_probe();
    let captured = Arc::clone(sent);
    let pane = cx.new(|cx| {
        let mut pane = ThreadPane::new(
            cx,
            Arc::new(move |request| {
                assert!(captured.lock().unwrap().replace(request).is_none());
            }),
            Arc::new(|| panic!("unexpected interrupt")),
            Arc::new(|| panic!("unexpected stop")),
        );
        pane.set_send_connection(1, Arc::from("mac"));
        open(&mut pane, "A");
        pane.theme_mode = theme;
        pane.layout_probe = Some(probe.clone());
        pane
    });
    (pane, probe)
}

fn measure_at(theme: ThemeMode, width: f32, height: f32, window: &mut Window, cx: &mut App) {
    let sent = Sent::default();
    let (pane, probe) = new_pane(theme, &sent, cx);
    pane.update(cx, |pane, cx| {
        let id = send(pane, &sent, "넘어갈 말", cx);
        pane.composer.replace_text_in_range(None, "남겨 둘 초안");
        pane.finish_moved_send(id, "B", cx).expect("moved");
    });
    let outer = prepaint_entity_in_window(pane, width, height, window, cx);
    let map = probe.lock().unwrap();
    let card = map["thread-moved-chat"];
    let composer = map["thread-composer-card"];
    let send = map["thread-send-btn"];
    let parts = [
        map["thread-moved-chat-title"],
        map["thread-moved-chat-body"],
        map[OPEN_ID],
    ];
    assert!(
        card.top() >= outer.top()
            && card.left() >= outer.left()
            && right_of(card) <= right_of(outer) + EPS,
        "card leaves the pane: {card:?} in {outer:?}"
    );
    assert!(
        bottom_of(card) <= px_f(composer.top()) + EPS && bottom_of(send) <= bottom_of(outer) + EPS,
        "card covers the composer: {card:?} {composer:?}"
    );
    assert!(
        (px_f(card.left()) - px_f(composer.left())).abs() <= EPS
            && (right_of(card) - right_of(composer)).abs() <= EPS,
        "card and composer edges differ: {card:?} {composer:?}"
    );
    for (index, part) in parts.iter().enumerate() {
        assert!(
            px_f(part.size.width) >= 28.0 && px_f(part.size.height) >= 12.0,
            "crushed: {part:?}"
        );
        assert!(
            px_f(part.left()) >= px_f(card.left()) + 14.0 - EPS
                && right_of(*part) <= right_of(card) - 14.0 + EPS
                && px_f(part.top()) >= px_f(card.top()) + 14.0 - EPS
                && bottom_of(*part) <= bottom_of(card) - 14.0 + EPS,
            "part leaves the card: {part:?} in {card:?}"
        );
        if index > 0 {
            assert!(
                bottom_of(parts[index - 1]) <= px_f(part.top()) + EPS,
                "parts overlap: {parts:?}"
            );
        }
    }
    println!(
        "moved_chat {theme:?} width={width} card=({:.1}x{:.1}) button=({:.1}x{:.1})",
        px_f(card.size.width),
        px_f(card.size.height),
        px_f(parts[2].size.width),
        px_f(parts[2].size.height)
    );
}

fn follow_the_card(window: &mut Window, cx: &mut App) {
    let sent = Sent::default();
    let (pane, probe) = new_pane(ThemeMode::Light, &sent, cx);
    let mut drawn = |cx: &mut App| {
        probe.lock().unwrap().clear();
        prepaint_entity_in_window(pane.clone(), 780.0, 640.0, window, cx);
        let shown = probe.lock().unwrap().contains_key("thread-moved-chat");
        assert_eq!(shown, pane.read(cx).moved_chat().is_some());
        shown
    };
    assert!(!drawn(cx));

    pane.update(cx, |pane, cx| {
        let id = send(pane, &sent, "넘어갈 말", cx);
        pane.composer.replace_text_in_range(None, "남겨 둘 초안");
        let moved = pane.finish_moved_send(id, "B", cx).expect("moved");
        assert!(moved.intent.is_some() && !moved.stop && moved.from.as_ref() == "A");
        assert!(!pane.sending() && !pane.waits_for_answer());
        assert_eq!(pane.composer.text(), "남겨 둘 초안");
        assert_eq!(pane.moved_chat(), Some("B"));
        assert!(pane.chat_leads_to("A", "B") && !pane.chat_leads_to("B", "A"));
        assert!(pane.awaits_listing("B"));
        list(pane, "mac", &["A"]);
        assert!(pane.awaits_listing("B"));
        list(pane, "mac", &["B", "other"]);
        assert!(!pane.awaits_listing("B"));
        assert_eq!(pane.moved_chat(), Some("B"));
        list(pane, "mac", &["A"]);
        assert_eq!(pane.moved_chat(), None, "the chat left the list");
        assert!(!pane.awaits_listing("B"));
        list(pane, "mac", &["B", "other"]);
        pane.note_listed(Some(&Arc::from("mac")), None::<std::iter::Empty<&str>>);
        assert_eq!(pane.moved_chat(), Some("B"), "no list is not an empty list");
        list(pane, "studio", &["other"]);
        assert_eq!(pane.moved_chat(), Some("B"), "another computer's list");
        pane.suspend_send();
        assert_eq!(pane.moved_chat(), None, "no card while switching computers");
        assert!(!pane.chat_leads_to("A", "B"));
        list(pane, "studio", &["other"]);
        list(pane, "mac", &["other"]);
        pane.set_send_connection(1, Arc::from("mac"));
        open(pane, "A");
        assert_eq!(pane.moved_chat(), Some("B"));
    });
    assert!(drawn(cx));

    pane.update(cx, |pane, _| {
        open(pane, "B");
        assert!(pane.composer.text().is_empty());
    });
    assert!(!drawn(cx));

    pane.update(cx, |pane, _| {
        pane.set_send_connection(2, Arc::from("studio"));
        open(pane, "A");
    });
    assert!(!drawn(cx));

    pane.update(cx, |pane, cx| {
        pane.set_send_connection(3, Arc::from("mac"));
        open(pane, "B");
        open(pane, "A");
        assert_eq!(pane.composer.text(), "남겨 둘 초안");
        let id = send(pane, &sent, "실패할 말", cx);
        pane.finish_send(id, Err(SendFailure::Rejected("거절".into())), cx);
        assert_eq!(pane.moved_chat(), Some("B"));
        let id = send(pane, &sent, "다른 곳으로 가는 말", cx);
        pane.sent_elsewhere(id);
        pane.finish_send(id, Ok(()), cx);
        assert_eq!(
            pane.moved_chat(),
            Some("B"),
            "words handed to another chat did not stay here"
        );
        let id = send(pane, &sent, "또 넘어갈 말", cx);
        open(pane, "other");
        let moved = pane.finish_moved_send(id, "C", cx).expect("moved");
        assert!(moved.intent.is_none(), "the reader already left this chat");
        assert_eq!(pane.moved_chat(), None);
        open(pane, "A");
        assert_eq!(pane.moved_chat(), Some("C"));
    });
    assert!(drawn(cx));

    pane.update(cx, |pane, cx| {
        let id = send(pane, &sent, "멈출 말", cx);
        pane.pending_stop_after_send = true;
        let moved = pane.finish_moved_send(id, "D", cx).expect("moved");
        assert!(
            moved.stop,
            "the stop belongs to the chat that got the message"
        );
        assert!(!pane.pending_stop_after_send);
        let id = send(pane, &sent, "여기 남는 말", cx);
        pane.finish_send(id, Ok(()), cx);
        assert_eq!(pane.moved_chat(), None);
    });
    assert!(!drawn(cx));
    println!("moved_chat card follows the chat and the computer");
}

fn desk_state(seq: u64, sessions: Option<&[&str]>) -> DeskState {
    let snapshot = sessions.map(|ids| {
        let sessions: Vec<_> = ids
            .iter()
            .map(|id| json!({ "id": id, "status": "idle" }))
            .collect();
        serde_json::from_value::<Snapshot>(json!({
            "seq": seq,
            "sessions": sessions,
            "runner": { "state": "connected", "providers": [] }
        }))
        .expect("snapshot")
    });
    DeskState {
        snapshot,
        inbox: Vec::new(),
        last_seq: seq,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    }
}

fn switch_computers(window: &mut Window, cx: &mut App) {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("runtime");
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::new(runtime), ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    let local = ConnectionMode::Local {
        is_standalone: false,
        identity: None,
    };
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend.clone(),
            bench,
            ui_rx,
            None,
            local,
            None,
            None,
        )
    });
    let connect = |computer: &str| {
        let config = DeskConfig::new("http://127.0.0.1:9", "token").expect("config");
        backend.connect_client_with_mode(
            DeskClient::new(config).expect("client"),
            ConnectionMode::Remote {
                destination: computer.to_owned(),
                instance_id: "one".to_owned(),
                local_port: 9,
            },
        );
        backend.connection_generation()
    };
    let tell = |message: BackendMsg, cx: &mut App| {
        app.update(cx, |app, cx| {
            let slot = app.session_slot.clone();
            app.handle_backend_msg(message, &slot, cx);
        });
    };
    let card = |cx: &mut App| {
        app.update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, _| {
                open(pane, "A");
                pane.moved_chat().map(str::to_owned)
            })
        })
    };
    let waits = |id: &str, cx: &mut App| app.read(cx).thread_pane.read(cx).awaits_listing(id);
    let listed = |connection: u64, seq: u64, sessions: Option<&[&str]>| {
        BackendMsg::ConnectionSnapshotUpdated(connection, Box::new(desk_state(seq, sessions)))
    };

    let last_session_dir =
        std::env::temp_dir().join(format!("af-moved-chat-persist-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&last_session_dir);
    let last_session_file = last_session_dir.join("last-active-session.json");
    app.update(cx, |app, _| {
        app.last_session_path = Some(last_session_file.clone());
    });
    let mac = connect("mac");
    tell(listed(mac, 1, Some(&["A"])), cx);
    app.update(cx, |app, cx| {
        app.center_mode = CenterMode::Project;
        app.active_session_id = Some("A".to_owned());
        app.thread_pane.update(cx, |pane, cx| {
            open(pane, "A");
            assert!(pane.retry_session_prompt(mac, "A", "넘어갈 말".to_owned(), cx));
        });
    });
    tell(
        BackendMsg::ChatSendFinished {
            request: 1,
            result: Ok(Some("B".to_owned())),
        },
        cx,
    );
    assert_eq!(app.read(cx).active_session_id.as_deref(), Some("B"));
    assert_eq!(
        crate::load_last_active_session(&last_session_file).as_deref(),
        Some("B"),
        "following a moved chat must persist the new session"
    );
    assert_eq!(card(cx).as_deref(), Some("B"));
    assert!(waits("B", cx));

    tell(listed(mac, 2, Some(&["A", "B"])), cx);
    assert!(!waits("B", cx), "the computer's own list was not noted");
    tell(listed(mac, 3, None), cx);
    assert_eq!(card(cx).as_deref(), Some("B"), "a state without a list");
    tell(listed(mac, 4, Some(&[])), cx);
    assert_eq!(card(cx), None, "an empty list");
    tell(listed(mac, 5, Some(&["A", "B"])), cx);
    assert_eq!(card(cx).as_deref(), Some("B"));

    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, _| {
            pane.expect_listing("C");
            pane.expect_listing("D");
        });
        app.center_mode = CenterMode::Project;
        app.active_session_id = Some("D".to_owned());
    });
    connect("studio");
    tell(
        BackendMsg::StateUpdated(Box::new(desk_state(1, Some(&["C"])))),
        cx,
    );
    assert_ne!(
        app.read(cx).active_session_id.as_deref(),
        Some("D"),
        "another computer's list kept this computer's chat"
    );

    let mac = connect("mac");
    tell(listed(mac, 1, Some(&["A", "B"])), cx);
    assert!(
        waits("C", cx),
        "another computer's list answered for this one"
    );
    assert_eq!(card(cx).as_deref(), Some("B"));

    app.update(cx, |app, cx| {
        app.thread_pane.update(cx, |pane, cx| {
            assert!(pane.retry_session_prompt(mac, "F", "보관될 말".to_owned(), cx));
        });
    });
    tell(
        BackendMsg::ChatSendFinished {
            request: 2,
            result: Ok(Some("E".to_owned())),
        },
        cx,
    );
    let card_on_f = |cx: &mut App| {
        app.update(cx, |app, cx| {
            app.thread_pane.update(cx, |pane, _| {
                open(pane, "F");
                pane.moved_chat().map(str::to_owned)
            })
        })
    };
    assert_eq!(card_on_f(cx).as_deref(), Some("E"));
    assert!(waits("E", cx));
    app.update(cx, |app, _| {
        app.center_mode = CenterMode::Project;
        app.active_session_id = Some("E".to_owned());
    });
    let mut archived = desk_state(2, Some(&["A", "B", "F", "E"]));
    for session in archived.snapshot.iter_mut().flat_map(|s| &mut s.sessions) {
        if session.id == "E" {
            session.archived_at = Some("2026-12-23T00:00:00Z".to_owned());
        }
    }
    tell(
        BackendMsg::ConnectionSnapshotUpdated(mac, Box::new(archived)),
        cx,
    );
    assert!(
        !waits("E", cx),
        "a chat archived before the list showed it is still waited for"
    );
    assert_eq!(card_on_f(cx), None);
    assert_ne!(app.read(cx).active_session_id.as_deref(), Some("E"));

    let mut archived_target = desk_state(3, Some(&["A", "B", "F", "G"]));
    for session in archived_target
        .snapshot
        .iter_mut()
        .flat_map(|s| &mut s.sessions)
    {
        if session.id == "G" {
            session.archived_at = Some("2026-12-23T00:00:00Z".to_owned());
        }
    }
    tell(
        BackendMsg::ConnectionSnapshotUpdated(mac, Box::new(archived_target)),
        cx,
    );
    app.update(cx, |app, cx| {
        app.center_mode = CenterMode::Project;
        app.active_session_id = Some("F".to_owned());
        app.persist_last_active_session("F");
        app.thread_pane.update(cx, |pane, cx| {
            open(pane, "F");
            assert!(pane.retry_session_prompt(mac, "F", "보관 대상 말".to_owned(), cx));
        });
    });
    tell(
        BackendMsg::ChatSendFinished {
            request: 3,
            result: Ok(Some("G".to_owned())),
        },
        cx,
    );
    assert!(
        !waits("G", cx),
        "an already-archived target must not be waited for"
    );
    assert_eq!(card_on_f(cx), None);
    assert_eq!(
        app.read(cx).active_session_id.as_deref(),
        Some("F"),
        "following must not jump to an already-archived target"
    );
    assert_eq!(
        crate::load_last_active_session(&last_session_file).as_deref(),
        Some("F"),
        "last session must not persist an already-archived target"
    );
    let _ = std::fs::remove_dir_all(&last_session_dir);

    tell(
        BackendMsg::RealtimeConnectionChanged(ConnectionState::Disconnected),
        cx,
    );
    assert_eq!(
        card(cx).as_deref(),
        Some("B"),
        "the chat stays readable over a dropped connection, so does its card"
    );
    println!("moved_chat lists stay with their computer");
}
