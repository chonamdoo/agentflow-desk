use std::sync::{Arc, Mutex};

use gpui::{AppContext, Context, IntoElement};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::remote_access::ComposerStart;
use crate::remote_login_modal::{LoginHost, StartReadiness};
use crate::theme::ThemeMode;
use crate::thread_pane::ThreadPane;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};

const SOURCES: &[&str] = &[
    "thread_pane.rs",
    "send_recovery.rs",
    "moved_chat.rs",
    "slash_commands.rs",
    "remote_access.rs",
];
pub(super) const SESSION_ID: &str = "session-demo";

fn expected_composer_actions() -> Vec<String> {
    super::sv(&["svg-button:thread-attach-btn", "svg-button:thread-send-btn"])
}

fn expected_moved_chat() -> Vec<String> {
    super::sv(&[
        "id:thread-moved-chat-open",
        "svg-button:thread-attach-btn",
        "svg-button:thread-send-btn",
    ])
}

fn expected_no_account() -> Vec<String> {
    super::sv(&[
        "id:composer-host-chip",
        "이 컴퓨터에 로그인된 AI 계정이 없어요",
        "지금 로그인",
        "svg-button:thread-send-btn",
    ])
}

fn expected_followup_suggestion() -> Vec<String> {
    super::sv(&[
        "id:composer-followup-apply",
        "변경된 테스트를 실행해서 회귀가 없는지 확인해 줘",
        "svg-button:thread-attach-btn",
        "svg-button:thread-send-btn",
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
        state: "moved-chat",
        class: StateClass::Typical,
        build: moved_chat,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_moved_chat),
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
        state: "followup-suggestion",
        class: StateClass::Typical,
        build: followup_suggestion,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_followup_suggestion),
        min_nodes: None,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "no-account",
        class: StateClass::Blocked,
        build: no_account,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_no_account),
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

fn moved_chat(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, sent, cx| {
        pane.composer
            .replace_text_in_range(None, "이 파일들의 변경 사항을 확인해 주세요.");
        pane.trigger_send(cx);
        let intent = sent
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
            .unwrap_or_else(|| panic!("trigger_send did not hand a SendIntent to on_send"));
        pane.composer
            .replace_text_in_range(None, "아직 보내지 않은 글");
        pane.finish_moved_send(intent.id, "session-next", cx)
            .unwrap_or_else(|| panic!("the send did not move to another chat"));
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

fn no_account(fx: &mut FixtureCx) -> GalleryView {
    let theme = fx.theme;
    let pane = fx.app.new(|cx| {
        let mut pane = new_pane(cx, theme, Arc::new(Mutex::new(None)));
        pane.begin_new_task_draft(Some("proj-demo".into()));
        pane.new_task_project_name = Some("데모 프로젝트".into());
        pane.composer
            .replace_text_in_range(None, "로그인하기 전에 쓰던 글");
        pane.start = Some(ComposerStart::new(
            LoginHost {
                label: "내 클라우드".into(),
                terms_id: Some("host-demo".into()),
            },
            StartReadiness::Missing,
        ));
        pane.start_tx = Some(async_channel::unbounded().0);
        pane
    });
    Box::new(move || pane.clone().into_any_element())
}

fn followup_suggestion(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, _, _| {
        pane.set_followups(
            SESSION_ID,
            Some(desk_protocol::SessionFollowups {
                item_id: "fu-gallery-1".into(),
                turn_id: Some("turn-1".into()),
                suggestions: vec![
                    desk_protocol::FollowupSuggestion {
                        prompt: "변경된 테스트를 실행해서 회귀가 없는지 확인해 줘".into(),
                        label: Some("테스트".into()),
                    },
                    desk_protocol::FollowupSuggestion {
                        prompt: "PR 초안을 정리해 줘".into(),
                        label: None,
                    },
                ],
            }),
        );
    })
}

pub(super) fn session(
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
