use std::sync::{Arc, Mutex};

use desk_protocol::QueuedMessage;
use gpui::{AppContext, Context, IntoElement};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::ThemeMode;
use crate::thread_pane::ThreadPane;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::kept_messages::{QueueAction, QueueReply};

const SOURCES: &[&str] = &[
    "thread_pane.rs",
    "send_recovery.rs",
    "slash_commands.rs",
    "kept_messages.rs",
];
const SESSION_ID: &str = "session-demo";

fn expected_composer_actions() -> Vec<String> {
    super::sv(&["svg-button:thread-attach-btn", "svg-button:thread-send-btn"])
}

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "send-failed",
        class: StateClass::Blocked,
        build: send_failed,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "earlier-draft",
        class: StateClass::Typical,
        build: earlier_draft,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "kept-messages",
        class: StateClass::Typical,
        build: kept_messages,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "kept-delete-confirm",
        class: StateClass::Blocked,
        build: kept_delete_confirm,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_composer_actions),
        min_nodes: None,
    },
];

type Sent = Arc<Mutex<Option<Arc<SendIntent>>>>;

fn typical(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, _| {
        pane.composer
            .replace_text_in_range(None, "이 파일들의 변경 사항을 확인해 주세요.");
    })
}

fn send_failed(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, sent, cx| {
        pane.composer
            .replace_text_in_range(None, "이 파일들의 변경 사항을 확인해 주세요.");
        pane.trigger_send(cx);
        let intent = sent
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or_else(|| panic!("trigger_send did not hand a SendIntent to on_send"));
        pane.finish_send(
            intent.id,
            Err(SendFailure::Rejected(
                "메시지를 받지 못했어요. 첨부 파일을 확인한 뒤 다시 보내세요.".into(),
            )),
            cx,
        );
    })
}

fn hold_two_messages(pane: &mut ThreadPane, cx: &mut Context<ThreadPane>) {
    let message = |id: &str, text: &str| QueuedMessage {
        id: id.into(),
        input: serde_json::json!({ "text": text }),
    };
    pane.apply_queue_reply(
        SESSION_ID,
        QueueReply {
            action: QueueAction::Load,
            outcome: Ok(()),
            messages: Some(vec![
                message("turn-1", "검토 의견을 반영한 뒤 다시 알려 주세요."),
                message("turn-2", "끝나면 변경 요약도 함께 적어 주세요."),
            ]),
        },
        cx,
    );
}

fn kept_messages(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| hold_two_messages(pane, cx))
}

fn kept_delete_confirm(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, cx| {
        hold_two_messages(pane, cx);
        pane.press_delete_kept("turn-1", cx);
    })
}

fn earlier_draft(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = new_pane(cx, theme, Arc::new(Mutex::new(None)));
        pane.begin_new_task_draft(Some("proj-demo".into()));
        pane.new_task_project_name = Some("데모 프로젝트".into());
        pane.composer.replace_text_in_range(None, "이전 초안 내용");
        pane.begin_new_task_draft(Some("proj-demo".into()));
        pane.new_task_project_name = Some("데모 프로젝트".into());
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn session(
    fx: &mut FixtureCx,
    prepare: fn(&mut ThreadPane, &Sent, &mut Context<ThreadPane>),
) -> GalleryView {
    let theme = fx.theme;
    let sent: Sent = Arc::new(Mutex::new(None));
    let pane = fx.app.new(|cx| {
        let mut pane = new_pane(cx, theme, sent.clone());
        pane.begin_session_load(SESSION_ID);
        pane.set_items(SESSION_ID.into(), Vec::new());
        pane.displayed_session_id = Some(SESSION_ID.into());
        pane.session_status = "idle".into();
        prepare(&mut pane, &sent, cx);
        if pane.loading {
            panic!(
                "the thread pane is still in the loading state; the fixture must show the composer"
            );
        }
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn new_pane(cx: &mut Context<ThreadPane>, theme: ThemeMode, sent: Sent) -> ThreadPane {
    let mut pane = ThreadPane::new(
        cx,
        Arc::new(move |intent| {
            if let Ok(mut slot) = sent.lock() {
                *slot = Some(intent);
            }
        }),
        Arc::new(|| {}),
        Arc::new(|| {}),
    );
    pane.set_send_connection(1, Arc::from("gallery"));
    pane.theme_mode = theme;
    pane
}
