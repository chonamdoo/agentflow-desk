use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{AppContext, Context, IntoElement};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::ThemeMode;
use crate::thread_pane::ThreadPane;
use crate::thread_pane::chat_send::{SendFailure, SendIntent};

const SOURCES: &[&str] = &["thread_pane.rs", "send_recovery.rs"];
const SESSION_ID: &str = "session-demo";
const BUSY_ELAPSED: Duration = Duration::from_millis(12_300);

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "typical",
        class: StateClass::Typical,
        build: typical,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "send-failed",
        class: StateClass::Blocked,
        build: send_failed,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "sending",
        class: StateClass::Busy,
        build: sending,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
    },
    GalleryEntry {
        screen: ScreenId::ThreadComposer,
        state: "earlier-draft",
        class: StateClass::Typical,
        build: earlier_draft,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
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

fn sending(fx: &mut FixtureCx) -> GalleryView {
    session(fx, |pane, sent, cx| {
        let frozen = Instant::now();
        pane.now_override = Some(frozen);
        pane.composer
            .replace_text_in_range(None, "이 파일들의 변경 사항을 확인해 주세요.");
        pane.trigger_send(cx);
        if sent.lock().ok().and_then(|slot| slot.clone()).is_none() {
            panic!("trigger_send did not hand a SendIntent to on_send");
        }
        if !pane.sending() {
            panic!("the thread pane left the sending state before the frame was drawn");
        }
        pane.now_override = Some(frozen + BUSY_ELAPSED);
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
