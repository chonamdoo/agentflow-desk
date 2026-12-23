use super::*;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::moved_chat::OPEN_ID;

type Sent = Arc<Mutex<Option<Arc<SendIntent>>>>;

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
        pane.note_listed(["A"].into_iter());
        assert!(pane.awaits_listing("B"));
        pane.note_listed(["B", "other"].into_iter());
        assert!(!pane.awaits_listing("B"));
        assert_eq!(pane.moved_chat(), Some("B"));
        pane.note_listed(["A"].into_iter());
        assert_eq!(pane.moved_chat(), None, "the chat left the list");
        assert!(!pane.awaits_listing("B"));
        pane.note_listed(["B", "other"].into_iter());
        pane.suspend_send();
        assert_eq!(pane.moved_chat(), None, "no card over a dropped connection");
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
