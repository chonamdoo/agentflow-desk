use std::sync::{Arc, Mutex};

use desk_protocol::{SessionSnapshot, transcript::QueuedMessage};
use gpui::{AppContext, Context, IntoElement};
use serde_json::{Value, json};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::ThemeMode;
use crate::thread_pane::ThreadPane;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};
use crate::thread_pane::unsent_message::join_queue;

const SOURCES: &[&str] = &[
    "thread_pane.rs",
    "send_recovery.rs",
    "slash_commands.rs",
    "unsent_message.rs",
];
const SESSION_ID: &str = "session-demo";

fn expected_composer_actions() -> Vec<String> {
    super::sv(&["svg-button:thread-attach-btn", "svg-button:thread-send-btn"])
}

fn expected_waiting() -> Vec<String> {
    super::sv(&[
        "답변이 끝나면 이어서 볼게요",
        "보내기 취소",
        "보내지 않은 말이에요. 첨부는 다시 골라 주세요.",
        "입력창에 넣기",
    ])
}

fn expected_left_over() -> Vec<String> {
    super::sv(&[
        "아직 보내지 않았어요",
        "보내기 취소",
        "보내지 않은 말이에요. 첨부는 다시 골라 주세요.",
        "입력창에 넣기",
    ])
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
        state: "waiting-messages",
        class: StateClass::Typical,
        build: waiting_messages,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_waiting),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "left-over-messages",
        class: StateClass::Typical,
        build: left_over_messages,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_left_over),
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

fn waiting_messages(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, _| show_messages(pane, "running"))
}

fn left_over_messages(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, _| show_messages(pane, "idle"))
}

fn show_messages(pane: &mut ThreadPane, status: &str) {
    let at = "2026-12-23T00:00:00Z";
    let turn = |id: &str, status: &str| {
        json!({
            "id": id, "threadId": "thread", "sessionId": SESSION_ID, "status": status,
            "startedAt": at
        })
    };
    let said = |turn: &str, status: &str, text: &str, files: Value| {
        json!({
            "sessionId": SESSION_ID, "threadId": "thread", "turnId": turn, "position": 1,
            "createdAt": at, "updatedAt": at,
            "item": {
                "id": format!("said-{turn}"), "kind": "user_message", "status": status,
                "input": {"text": text, "attachments": files}
            }
        })
    };
    let snapshot: SessionSnapshot = serde_json::from_value(json!({
        "seq": 1,
        "session": {
            "id": SESSION_ID, "projectId": "proj-demo", "role": "pm", "purpose": "",
            "provider": "claude", "status": status, "cwd": "/tmp/demo",
            "createdAt": at, "updatedAt": at
        },
        "turns": [turn("t1", "running"), turn("t2", "queued"), turn("t3", "cancelled")],
        "items": [
            said("t1", "completed", "로그인 화면을 고쳐 주세요.", json!([])),
            said(
                "t2",
                "completed",
                "버튼 글도 바꿔 주세요. 짧은 글이면 좋겠고, 누르면 무엇을 하는지 바로 알 수 있어야 해요.",
                json!([]),
            ),
            said(
                "t3",
                "cancelled",
                "끝나면 알려 주세요.",
                json!([{"kind": "text", "name": "메모.txt", "text": "메모"}]),
            ),
        ]
    }))
    .unwrap_or_else(|err| panic!("the demo conversation must parse: {err}"));
    let mut items = crate::backend::build_thread_items(&snapshot);
    join_queue(
        &mut items,
        &[QueuedMessage {
            id: "turn-t2".into(),
        }],
    );
    pane.set_items(SESSION_ID.into(), items);
    pane.session_status = status.into();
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
