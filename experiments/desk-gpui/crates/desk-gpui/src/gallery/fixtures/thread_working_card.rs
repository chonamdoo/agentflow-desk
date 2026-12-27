use std::time::{Duration, Instant};

use gpui::{IntoElement, ParentElement, Styled, div, px};

use crate::gallery::registry::{
    FixtureCx, GalleryEntry, GalleryView, ScreenId, StateClass, ThemeSet, ViewportSet,
};
use crate::theme::{ThemePalette, space};
use crate::thread_pane::login_again::{login_again_card, login_again_words};
use crate::thread_pane::{ThreadItemView, ThreadRoleKind, build_thread_working_card_data};
use crate::working_card::{
    WorkingCardCallbacks, WorkingCardData, format_elapsed_ko, render_working_card,
};

const SOURCES: &[&str] = &["working_card.rs", "thread_pane.rs", "login_again.rs"];
const SESSION_ID: &str = "session-demo";
const ELAPSED_MS: u64 = 12_000;

pub const ENTRIES: &[GalleryEntry] = &[
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "done",
        class: StateClass::Typical,
        build: done,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(11),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "sending",
        class: StateClass::Busy,
        build: sending,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_elapsed),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "auth-expired",
        class: StateClass::Blocked,
        build: auth_expired,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_auth_expired),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "auth-detail",
        class: StateClass::LongText,
        build: auth_detail,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_auth_detail),
        min_nodes: Some(12),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "auth-signed-in",
        class: StateClass::Typical,
        build: auth_signed_in,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_auth_signed_in),
        min_nodes: Some(11),
    },
    GalleryEntry {
        screen: ScreenId::ThreadWorkingCard,
        state: "auth-guide-blocked",
        class: StateClass::Blocked,
        build: auth_guide_blocked,
        viewports: ViewportSet::DEFAULT,
        themes: ThemeSet::DEFAULT,
        sources: SOURCES,
        expect: Some(expected_auth_guide_blocked),
        min_nodes: Some(12),
    },
];

fn expected_elapsed() -> Vec<String> {
    vec![format_elapsed_ko(ELAPSED_MS, false)]
}

fn expected_auth_expired() -> Vec<String> {
    vec![
        "프로바이더 로그인이 만료됐어요".to_string(),
        "다시 로그인".to_string(),
    ]
}

fn expected_auth_detail() -> Vec<String> {
    vec!["오류 정보 접기".to_string()]
}

fn expected_auth_signed_in() -> Vec<String> {
    vec![
        "다시 로그인했어요".to_string(),
        "이 요청만 다시 시도".to_string(),
    ]
}

fn expected_auth_guide_blocked() -> Vec<String> {
    vec![
        "모델 설정 열기".to_string(),
        "컴퓨터와 연결이 끊겨 지금은 할 수 없어요.".to_string(),
    ]
}

fn item(id: &str, role_kind: ThreadRoleKind, body: &str) -> ThreadItemView {
    ThreadItemView {
        id: id.to_string(),
        badge: String::new(),
        role_kind,
        body: body.to_string(),
        meta: None,
        error_summary: None,
        file_evidence: None,
        genui_blocks: None,
    }
}

fn done(fx: &mut FixtureCx) -> GalleryView {
    let items = [
        item(
            "item-user",
            ThreadRoleKind::User,
            "변경 사항을 확인해 주세요.",
        ),
        item("item-tool", ThreadRoleKind::Tool, "cargo test --locked"),
    ];
    card(fx, false, Some(ELAPSED_MS), &items)
}

fn sending(fx: &mut FixtureCx) -> GalleryView {
    card(fx, true, None, &[])
}

fn auth_items() -> [ThreadItemView; 2] {
    let mut err_item = item("item-error", ThreadRoleKind::Error, "unauthorized");
    err_item.badge = "오류".to_string();
    err_item.meta = Some("auth_required".to_string());
    [
        item("item-user", ThreadRoleKind::User, "상태를 확인해 주세요."),
        err_item,
    ]
}

fn auth_expired(fx: &mut FixtureCx) -> GalleryView {
    login_card(fx, false, false, false, None)
}

fn auth_detail(fx: &mut FixtureCx) -> GalleryView {
    login_card(fx, false, false, true, None)
}

fn auth_signed_in(fx: &mut FixtureCx) -> GalleryView {
    login_card(fx, true, false, false, None)
}

fn auth_guide_blocked(fx: &mut FixtureCx) -> GalleryView {
    login_card(
        fx,
        false,
        true,
        false,
        Some("컴퓨터와 연결이 끊겨 지금은 할 수 없어요."),
    )
}

fn login_card(
    fx: &mut FixtureCx,
    signed_in: bool,
    guide_only: bool,
    open: bool,
    blocked: Option<&'static str>,
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let items = auth_items();
    let mut data = working_data(false, Some(ELAPSED_MS), &items);
    data.note = None;
    let view = login_again_words(
        "프로바이더",
        "item-error".to_string(),
        "auth_required · 401 authentication_error: OAuth token has expired, please log in again to continue this request".to_string(),
        signed_in,
        guide_only,
        false,
        blocked,
    );
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(space::S6U))
            .child(render_working_card(
                &data,
                &WorkingCardCallbacks::default(),
                palette,
                false,
            ))
            .child(login_again_card(
                &view,
                open,
                palette,
                Box::new(|_, _, _| {}),
                Box::new(|_, _, _| {}),
            ))
            .into_any_element()
    })
}

fn working_data(
    sending: bool,
    final_elapsed_ms: Option<u64>,
    items: &[ThreadItemView],
) -> WorkingCardData {
    let started = Instant::now();
    let now = started + Duration::from_millis(ELAPSED_MS);
    build_thread_working_card_data(
        SESSION_ID,
        "idle",
        sending,
        items,
        None,
        Some(started),
        Some(started),
        final_elapsed_ms,
        false,
        false,
        now,
    )
    .unwrap_or_else(|| panic!("the working card data builder returned no card"))
}

fn card(
    fx: &mut FixtureCx,
    sending: bool,
    final_elapsed_ms: Option<u64>,
    items: &[ThreadItemView],
) -> GalleryView {
    let palette = ThemePalette::for_mode(fx.theme);
    let data = working_data(sending, final_elapsed_ms, items);
    Box::new(move || {
        div()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .p(px(space::S6U))
            .child(render_working_card(
                &data,
                &WorkingCardCallbacks::default(),
                palette,
                false,
            ))
            .into_any_element()
    })
}
